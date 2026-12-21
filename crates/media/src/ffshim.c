#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <math.h>

#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libavutil/avutil.h>
#include <libavutil/imgutils.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixdesc.h>
#include <libavutil/channel_layout.h>
#include <libavutil/display.h>
#include <libavutil/dict.h>
#include <libswscale/swscale.h>
#include <libswresample/swresample.h>

typedef struct ErVideoDecoder {
    AVFormatContext *fmt;
    AVCodecContext *dec;
    AVBufferRef *hw_device_ctx;
    enum AVPixelFormat hw_pix_fmt;
    int stream_idx;
    AVRational time_base;
    double duration_sec;
    double fps;
    int width;
    int height;
    int using_hw;
    double last_pts_sec;
    int eof_draining;
    AVPacket *pkt;
    AVFrame *frame;
    AVFrame *sw_frame;
    struct SwsContext *sws;
} ErVideoDecoder;

static enum AVPixelFormat select_hw_pix_fmt(AVCodecContext *ctx, const enum AVPixelFormat *pix_fmts) {
    ErVideoDecoder *d = (ErVideoDecoder *)ctx->opaque;
    if (d && d->hw_pix_fmt != AV_PIX_FMT_NONE) {
        for (const enum AVPixelFormat *p = pix_fmts; *p != AV_PIX_FMT_NONE; p++) {
            if (*p == d->hw_pix_fmt) {
                return *p;
            }
        }
    }
    return avcodec_default_get_format(ctx, pix_fmts);
}

ErVideoDecoder *er_video_open(const char *path, int prefer_hw) {
    av_log_set_level(AV_LOG_ERROR);

    ErVideoDecoder *d = (ErVideoDecoder *)calloc(1, sizeof(ErVideoDecoder));
    if (!d) return NULL;
    d->hw_pix_fmt = AV_PIX_FMT_NONE;
    d->last_pts_sec = -1e9;

    if (avformat_open_input(&d->fmt, path, NULL, NULL) < 0) goto fail;
    if (avformat_find_stream_info(d->fmt, NULL) < 0) goto fail;

    const AVCodec *codec = NULL;
    int idx = av_find_best_stream(d->fmt, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
    if (idx < 0 || !codec) goto fail;
    d->stream_idx = idx;

    AVStream *st = d->fmt->streams[idx];
    d->time_base = st->time_base;
    AVRational fr = av_guess_frame_rate(d->fmt, st, NULL);
    d->fps = (fr.num > 0 && fr.den > 0) ? av_q2d(fr) : 30.0;
    if (st->duration > 0) {
        d->duration_sec = st->duration * av_q2d(st->time_base);
    } else if (d->fmt->duration > 0) {
        d->duration_sec = (double)d->fmt->duration / (double)AV_TIME_BASE;
    } else {
        d->duration_sec = 0.0;
    }

    d->dec = avcodec_alloc_context3(codec);
    if (!d->dec) goto fail;
    if (avcodec_parameters_to_context(d->dec, st->codecpar) < 0) goto fail;

    d->dec->pkt_timebase = st->time_base;
    d->dec->thread_count = 0;
    d->dec->thread_type = FF_THREAD_FRAME | FF_THREAD_SLICE;

    const AVPixFmtDescriptor *st_desc = av_pix_fmt_desc_get((enum AVPixelFormat)st->codecpar->format);
    if (st_desc && (st_desc->flags & AV_PIX_FMT_FLAG_ALPHA)) {
        // Hardware D3D11VA surfaces (NV12/P010) strip alpha planes; use software decoding to preserve alpha.
        prefer_hw = 0;
    }

    if (prefer_hw) {
        for (int i = 0;; i++) {
            const AVCodecHWConfig *cfg = avcodec_get_hw_config(codec, i);
            if (!cfg) break;
            if ((cfg->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) &&
                cfg->device_type == AV_HWDEVICE_TYPE_D3D11VA) {
                if (av_hwdevice_ctx_create(&d->hw_device_ctx, AV_HWDEVICE_TYPE_D3D11VA, NULL, NULL, 0) == 0) {
                    d->hw_pix_fmt = cfg->pix_fmt;
                    d->dec->opaque = d;
                    d->dec->get_format = select_hw_pix_fmt;
                    d->dec->hw_device_ctx = av_buffer_ref(d->hw_device_ctx);
                    d->using_hw = 1;
                }
                break;
            }
        }
    }

    if (avcodec_open2(d->dec, codec, NULL) < 0) {
        if (d->using_hw) {
            avcodec_free_context(&d->dec);
            if (d->hw_device_ctx) av_buffer_unref(&d->hw_device_ctx);
            d->hw_pix_fmt = AV_PIX_FMT_NONE;
            d->using_hw = 0;
            d->dec = avcodec_alloc_context3(codec);
            if (!d->dec) goto fail;
            if (avcodec_parameters_to_context(d->dec, st->codecpar) < 0) goto fail;
            d->dec->pkt_timebase = st->time_base;
            d->dec->thread_count = 0;
            d->dec->thread_type = FF_THREAD_FRAME | FF_THREAD_SLICE;
            if (avcodec_open2(d->dec, codec, NULL) < 0) goto fail;
        } else {
            goto fail;
        }
    }

    d->width = d->dec->width;
    d->height = d->dec->height;
    d->pkt = av_packet_alloc();
    d->frame = av_frame_alloc();
    d->sw_frame = av_frame_alloc();
    if (!d->pkt || !d->frame || !d->sw_frame) goto fail;

    return d;

fail:
    if (d) {
        if (d->sws) sws_freeContext(d->sws);
        if (d->sw_frame) av_frame_free(&d->sw_frame);
        if (d->frame) av_frame_free(&d->frame);
        if (d->pkt) av_packet_free(&d->pkt);
        if (d->dec) avcodec_free_context(&d->dec);
        if (d->hw_device_ctx) av_buffer_unref(&d->hw_device_ctx);
        if (d->fmt) avformat_close_input(&d->fmt);
        free(d);
    }
    return NULL;
}

void er_video_close(ErVideoDecoder *d) {
    if (!d) return;
    if (d->sws) sws_freeContext(d->sws);
    if (d->sw_frame) av_frame_free(&d->sw_frame);
    if (d->frame) av_frame_free(&d->frame);
    if (d->pkt) av_packet_free(&d->pkt);
    if (d->dec) avcodec_free_context(&d->dec);
    if (d->hw_device_ctx) av_buffer_unref(&d->hw_device_ctx);
    if (d->fmt) avformat_close_input(&d->fmt);
    free(d);
}

void er_video_info(
    const ErVideoDecoder *d,
    int *out_w,
    int *out_h,
    double *out_fps,
    double *out_duration_sec,
    int *out_using_hw
) {
    if (!d) return;
    if (out_w) *out_w = d->width;
    if (out_h) *out_h = d->height;
    if (out_fps) *out_fps = d->fps;
    if (out_duration_sec) *out_duration_sec = d->duration_sec;
    if (out_using_hw) *out_using_hw = d->using_hw;
}

int er_video_seek_keyframe(ErVideoDecoder *d, double target_sec) {
    if (!d) return -1;
    if (target_sec < 0.0) target_sec = 0.0;
    int64_t ts = (int64_t)llround(target_sec / av_q2d(d->time_base));
    if (av_seek_frame(d->fmt, d->stream_idx, ts, AVSEEK_FLAG_BACKWARD) < 0) {
        if (avformat_seek_file(d->fmt, -1, INT64_MIN, (int64_t)(target_sec * AV_TIME_BASE), INT64_MAX, 0) < 0) {
            return -1;
        }
    }
    avcodec_flush_buffers(d->dec);
    d->eof_draining = 0;
    d->last_pts_sec = -1e9;
    return 0;
}

static double frame_pts_seconds(const ErVideoDecoder *d, const AVFrame *f) {
    int64_t ts = f->best_effort_timestamp;
    if (ts == AV_NOPTS_VALUE) ts = f->pts;
    if (ts == AV_NOPTS_VALUE) return d->last_pts_sec > -1e8 ? d->last_pts_sec + (1.0 / d->fps) : 0.0;
    return (double)ts * av_q2d(d->time_base);
}

static int step_raw_frame(ErVideoDecoder *d, AVFrame **out_cpu_frame, double *out_pts_sec) {
    /* 防止损坏流或时间戳异常时在读包循环里卡死 */
    for (int guard = 0; guard < 200000; guard++) {
        int ret = avcodec_receive_frame(d->dec, d->frame);
        if (ret == 0) {
            double pts = frame_pts_seconds(d, d->frame);
            d->last_pts_sec = pts;
            if (out_pts_sec) *out_pts_sec = pts;

            if (d->using_hw && d->frame->format == d->hw_pix_fmt) {
                av_frame_unref(d->sw_frame);
                if (av_hwframe_transfer_data(d->sw_frame, d->frame, 0) < 0) {
                    av_frame_unref(d->frame);
                    return -2;
                }
                d->sw_frame->color_range = d->frame->color_range;
                *out_cpu_frame = d->sw_frame;
            } else {
                *out_cpu_frame = d->frame;
            }
            return 1; // got a frame
        }
        if (ret == AVERROR_EOF) {
            return 0; // end of stream
        }
        if (ret != AVERROR(EAGAIN)) {
            return -1;
        }

        if (d->eof_draining) {
            return 0;
        }

        int r = av_read_frame(d->fmt, d->pkt);
        if (r < 0) {
            d->eof_draining = 1;
            avcodec_send_packet(d->dec, NULL);
            continue;
        }
        if (d->pkt->stream_index == d->stream_idx) {
            avcodec_send_packet(d->dec, d->pkt);
        }
        av_packet_unref(d->pkt);
    }
    return -3; // 超过步进上限
}

static int pack_frame_to_buffer(
    ErVideoDecoder *d,
    const AVFrame *src,
    int out_w,
    int out_h,
    uint8_t *out_buf,
    int *out_pix_kind,
    int *out_full_range
) {
    out_w &= ~1;
    out_h &= ~1;
    if (out_w <= 0 || out_h <= 0) return -1;

    int full_range = (src->color_range == AVCOL_RANGE_JPEG ||
                      src->format == AV_PIX_FMT_YUVJ420P ||
                      src->format == AV_PIX_FMT_YUVJ422P ||
                      src->format == AV_PIX_FMT_YUVJ444P) ? 1 : 0;
    if (out_full_range) *out_full_range = full_range;

    const AVPixFmtDescriptor *desc = av_pix_fmt_desc_get((enum AVPixelFormat)src->format);
    if (desc && (desc->flags & AV_PIX_FMT_FLAG_ALPHA)) {
        d->sws = sws_getCachedContext(
            d->sws,
            src->width,
            src->height,
            (enum AVPixelFormat)src->format,
            out_w,
            out_h,
            AV_PIX_FMT_RGBA,
            SWS_BILINEAR,
            NULL,
            NULL,
            NULL
        );
        if (!d->sws) return -2;
        uint8_t *dst_data[4] = { out_buf, NULL, NULL, NULL };
        int dst_linesize[4] = { out_w * 4, 0, 0, 0 };
        sws_scale(d->sws, (const uint8_t * const *)src->data, src->linesize, 0, src->height, dst_data, dst_linesize);
        if (out_pix_kind) *out_pix_kind = 2; // Straight RGBA8 with alpha
        return 0;
    }

    size_t y_plane = (size_t)out_w * (size_t)out_h;
    size_t uv_w = (size_t)(out_w / 2);
    size_t uv_h = (size_t)(out_h / 2);

    if (src->width == out_w && src->height == out_h &&
        (src->format == AV_PIX_FMT_YUV420P || src->format == AV_PIX_FMT_YUVJ420P)) {
        uint8_t *dst_y = out_buf;
        uint8_t *dst_u = dst_y + y_plane;
        uint8_t *dst_v = dst_u + uv_w * uv_h;
        for (int row = 0; row < out_h; row++) {
            memcpy(dst_y + (size_t)row * out_w, src->data[0] + (size_t)row * src->linesize[0], (size_t)out_w);
        }
        for (int row = 0; row < (int)uv_h; row++) {
            memcpy(dst_u + (size_t)row * uv_w, src->data[1] + (size_t)row * src->linesize[1], uv_w);
            memcpy(dst_v + (size_t)row * uv_w, src->data[2] + (size_t)row * src->linesize[2], uv_w);
        }
        if (out_pix_kind) *out_pix_kind = 0; // I420
        return 0;
    }

    if (src->width == out_w && src->height == out_h && src->format == AV_PIX_FMT_NV12) {
        uint8_t *dst_y = out_buf;
        uint8_t *dst_uv = dst_y + y_plane;
        for (int row = 0; row < out_h; row++) {
            memcpy(dst_y + (size_t)row * out_w, src->data[0] + (size_t)row * src->linesize[0], (size_t)out_w);
        }
        for (int row = 0; row < (int)uv_h; row++) {
            memcpy(dst_uv + (size_t)row * out_w, src->data[1] + (size_t)row * src->linesize[1], (size_t)out_w);
        }
        if (out_pix_kind) *out_pix_kind = 1; // NV12
        return 0;
    }

    enum AVPixelFormat src_fmt = (enum AVPixelFormat)src->format;
    if (src_fmt == AV_PIX_FMT_YUVJ420P) src_fmt = AV_PIX_FMT_YUV420P;
    if (src_fmt == AV_PIX_FMT_YUVJ422P) src_fmt = AV_PIX_FMT_YUV422P;
    if (src_fmt == AV_PIX_FMT_YUVJ444P) src_fmt = AV_PIX_FMT_YUV444P;

    d->sws = sws_getCachedContext(
        d->sws,
        src->width,
        src->height,
        src_fmt,
        out_w,
        out_h,
        AV_PIX_FMT_YUV420P,
        SWS_FAST_BILINEAR,
        NULL,
        NULL,
        NULL
    );
    if (!d->sws) return -2;

    uint8_t *dst_data[4] = {
        out_buf,
        out_buf + y_plane,
        out_buf + y_plane + uv_w * uv_h,
        NULL
    };
    int dst_linesize[4] = { out_w, (int)uv_w, (int)uv_w, 0 };
    sws_scale(d->sws, (const uint8_t * const *)src->data, src->linesize, 0, src->height, dst_data, dst_linesize);
    if (out_pix_kind) *out_pix_kind = 0; // I420
    return 0;
}

/// Steps sequentially by one frame. Returns 1 on success, 0 on EOF, <0 on error.
int er_video_next_frame(
    ErVideoDecoder *d,
    int out_w,
    int out_h,
    uint8_t *out_buf,
    double *out_pts_sec,
    int *out_pix_kind,
    int *out_full_range
) {
    AVFrame *cpu = NULL;
    double pts = 0.0;
    int st = step_raw_frame(d, &cpu, &pts);
    if (st <= 0) return st;

    int rc = pack_frame_to_buffer(d, cpu, out_w, out_h, out_buf, out_pix_kind, out_full_range);
    av_frame_unref(d->frame);
    av_frame_unref(d->sw_frame);
    if (rc < 0) return rc;
    if (out_pts_sec) *out_pts_sec = pts;
    return 1;
}

/// Seeks/steps to `target_sec` and decodes the exact frame at that timestamp.
int er_video_decode_at(
    ErVideoDecoder *d,
    double target_sec,
    int out_w,
    int out_h,
    uint8_t *out_buf,
    double *out_pts_sec,
    int *out_pix_kind,
    int *out_full_range
) {
    if (!d) return -1;
    if (target_sec < 0.0) target_sec = 0.0;
    double half_frame = 0.5 / (d->fps > 1.0 ? d->fps : 30.0);

    // Only seek if target is behind current position or far ahead (>0.75s).
    if (d->last_pts_sec < -1e8 || target_sec < d->last_pts_sec - half_frame || target_sec > d->last_pts_sec + 0.75) {
        if (er_video_seek_keyframe(d, target_sec) < 0) return -1;
    }

    int have_candidate = 0;
    double best_pts = 0.0;
    double prev_pts = -1e9;
    int stagnant = 0;
    /* GOP 内步进；PTS 不前进或超过上限则失败，交给上层软件解码回退 */
    for (int guard = 0; guard < 20000; guard++) {
        AVFrame *cpu = NULL;
        double pts = 0.0;
        int st = step_raw_frame(d, &cpu, &pts);
        if (st < 0) return st;
        if (st == 0) {
            return have_candidate ? 1 : 0;
        }
        /* B 帧 PTS 可能回退，只把时间戳完全不前进视为卡住 */
        if (fabs(pts - prev_pts) <= 1e-6) {
            stagnant++;
            if (stagnant >= 120) {
                av_frame_unref(d->frame);
                av_frame_unref(d->sw_frame);
                return -3;
            }
        } else {
            stagnant = 0;
        }
        prev_pts = pts;

        if (pts + half_frame >= target_sec) {
            int rc = pack_frame_to_buffer(d, cpu, out_w, out_h, out_buf, out_pix_kind, out_full_range);
            av_frame_unref(d->frame);
            av_frame_unref(d->sw_frame);
            if (rc < 0) return rc;
            if (out_pts_sec) *out_pts_sec = pts;
            return 1;
        }

        // Keep candidate only if near EOF, otherwise avoid packing intermediate frames!
        if (d->duration_sec > 0.0 && target_sec >= d->duration_sec - 2.0 / d->fps) {
            if (pack_frame_to_buffer(d, cpu, out_w, out_h, out_buf, out_pix_kind, out_full_range) == 0) {
                have_candidate = 1;
                best_pts = pts;
                if (out_pts_sec) *out_pts_sec = best_pts;
            }
        }
        av_frame_unref(d->frame);
        av_frame_unref(d->sw_frame);
    }
    return have_candidate ? 1 : -3;
}

/// Decodes the entire primary audio stream of `path` to interleaved stereo f32 at `target_rate`.
/// Caller frees `*out_samples` via `er_free_buffer`. Returns 0 on success, <0 if no audio or error.
int er_decode_audio_stereo_f32(
    const char *path,
    int target_rate,
    float **out_samples,
    size_t *out_frames
) {
    if (!path || !out_samples || !out_frames || target_rate <= 0) return -1;
    *out_samples = NULL;
    *out_frames = 0;

    AVFormatContext *fmt = NULL;
    AVCodecContext *dec = NULL;
    SwrContext *swr = NULL;
    AVPacket *pkt = NULL;
    AVFrame *frame = NULL;
    float *buf = NULL;
    size_t cap_frames = 0;
    size_t len_frames = 0;
    int rc = -1;

    if (avformat_open_input(&fmt, path, NULL, NULL) < 0) goto cleanup;
    if (avformat_find_stream_info(fmt, NULL) < 0) goto cleanup;

    const AVCodec *codec = NULL;
    int idx = av_find_best_stream(fmt, AVMEDIA_TYPE_AUDIO, -1, -1, &codec, 0);
    if (idx < 0 || !codec) goto cleanup;

    dec = avcodec_alloc_context3(codec);
    if (!dec) goto cleanup;
    if (avcodec_parameters_to_context(dec, fmt->streams[idx]->codecpar) < 0) goto cleanup;
    if (avcodec_open2(dec, codec, NULL) < 0) goto cleanup;

    AVChannelLayout out_ch = AV_CHANNEL_LAYOUT_STEREO;
    AVChannelLayout in_ch = dec->ch_layout;
    if (in_ch.nb_channels <= 0) {
        av_channel_layout_default(&in_ch, 2);
    }

    if (swr_alloc_set_opts2(
            &swr,
            &out_ch,
            AV_SAMPLE_FMT_FLT,
            target_rate,
            &in_ch,
            dec->sample_fmt,
            dec->sample_rate,
            0,
            NULL) < 0 || !swr) {
        goto cleanup;
    }
    if (swr_init(swr) < 0) goto cleanup;

    pkt = av_packet_alloc();
    frame = av_frame_alloc();
    if (!pkt || !frame) goto cleanup;

    cap_frames = (size_t)target_rate * 8;
    buf = (float *)malloc(cap_frames * 2 * sizeof(float));
    if (!buf) goto cleanup;

    int draining = 0;
    for (;;) {
        if (!draining) {
            int r = av_read_frame(fmt, pkt);
            if (r < 0) {
                draining = 1;
                avcodec_send_packet(dec, NULL);
            } else {
                if (pkt->stream_index == idx) {
                    avcodec_send_packet(dec, pkt);
                }
                av_packet_unref(pkt);
            }
        }

        for (;;) {
            int ret = avcodec_receive_frame(dec, frame);
            if (ret == AVERROR(EAGAIN)) break;
            if (ret == AVERROR_EOF) goto flush_swr;
            if (ret < 0) goto cleanup;

            int max_out = swr_get_out_samples(swr, frame->nb_samples);
            if (max_out < 0) max_out = frame->nb_samples + 256;
            if (len_frames + (size_t)max_out > cap_frames) {
                cap_frames = (len_frames + (size_t)max_out) * 2;
                float *nb = (float *)realloc(buf, cap_frames * 2 * sizeof(float));
                if (!nb) goto cleanup;
                buf = nb;
            }
            uint8_t *out_ptr[1] = { (uint8_t *)(buf + len_frames * 2) };
            int converted = swr_convert(swr, out_ptr, max_out, (const uint8_t **)frame->extended_data, frame->nb_samples);
            if (converted > 0) len_frames += (size_t)converted;
            av_frame_unref(frame);
        }
        if (draining) break;
    }

flush_swr:
    for (;;) {
        int max_out = swr_get_out_samples(swr, 0);
        if (max_out <= 0) break;
        if (len_frames + (size_t)max_out > cap_frames) {
            cap_frames = len_frames + (size_t)max_out + 1024;
            float *nb = (float *)realloc(buf, cap_frames * 2 * sizeof(float));
            if (!nb) goto cleanup;
            buf = nb;
        }
        uint8_t *out_ptr[1] = { (uint8_t *)(buf + len_frames * 2) };
        int converted = swr_convert(swr, out_ptr, max_out, NULL, 0);
        if (converted <= 0) break;
        len_frames += (size_t)converted;
    }

    *out_samples = buf;
    *out_frames = len_frames;
    buf = NULL;
    rc = 0;

cleanup:
    if (buf) free(buf);
    if (frame) av_frame_free(&frame);
    if (pkt) av_packet_free(&pkt);
    if (swr) swr_free(&swr);
    if (dec) avcodec_free_context(&dec);
    if (fmt) avformat_close_input(&fmt);
    return rc;
}

void er_free_buffer(void *ptr) {
    if (ptr) free(ptr);
}

typedef struct ErProbeInfo {
    int kind;             // 0 = video, 1 = audio, 2 = image
    int coded_width;
    int coded_height;
    int display_width;
    int display_height;
    int rotation_deg;     // 0, 90, 180, 270 clockwise
    double fps;
    double duration_sec;
    int has_audio;
    int audio_sample_rate;
    int color_trc;        // AVColorTransferCharacteristic
    int color_primaries;  // AVColorPrimaries
    int color_space;      // AVColorSpace
    int color_range;      // AVColorRange
    int is_apple_log;     // 0 = no, 1 = appleLog, 2 = appleLog2
    int has_alpha;        // 1 if pixel format carries an alpha channel
} ErProbeInfo;

static int normalize_rotation(int deg) {
    int r = deg % 360;
    if (r < 0) r += 360;
    if (r >= 45 && r < 135) return 90;
    if (r >= 135 && r < 225) return 180;
    if (r >= 225 && r < 315) return 270;
    return 0;
}

static int detect_stream_rotation(const AVStream *st) {
    // 1) Check display matrix packet side data (standard in MP4/MOV)
    const AVPacketSideData *sd = av_packet_side_data_get(
        st->codecpar->coded_side_data,
        st->codecpar->nb_coded_side_data,
        AV_PKT_DATA_DISPLAYMATRIX
    );
    if (sd && sd->size >= 9 * sizeof(int32_t)) {
        double theta = -av_display_rotation_get((const int32_t *)sd->data);
        if (isfinite(theta)) {
            return normalize_rotation((int)llround(theta));
        }
    }
    // 2) Fallback: stream metadata "rotate"
    AVDictionaryEntry *tag = av_dict_get(st->metadata, "rotate", NULL, 0);
    if (tag && tag->value) {
        return normalize_rotation(atoi(tag->value));
    }
    return 0;
}

static int detect_apple_log(const AVFormatContext *fmt, const AVStream *st) {
    AVDictionaryEntry *e = NULL;
    while ((e = av_dict_get(st->metadata, "", e, AV_DICT_IGNORE_SUFFIX))) {
        if (e->value && strstr(e->value, "apple-log")) {
            return (strstr(e->value, "wide-gamut") || strstr(e->value, "apple-log2")) ? 2 : 1;
        }
    }
    e = NULL;
    while ((e = av_dict_get(fmt->metadata, "", e, AV_DICT_IGNORE_SUFFIX))) {
        if (e->value && strstr(e->value, "apple-log")) {
            return (strstr(e->value, "wide-gamut") || strstr(e->value, "apple-log2")) ? 2 : 1;
        }
    }
    return 0;
}

static int is_still_image_stream(const AVFormatContext *fmt, const AVStream *st) {
    enum AVCodecID cid = st->codecpar->codec_id;
    int is_img_codec = (cid == AV_CODEC_ID_MJPEG || cid == AV_CODEC_ID_PNG ||
                        cid == AV_CODEC_ID_BMP || cid == AV_CODEC_ID_TIFF ||
                        cid == AV_CODEC_ID_WEBP || cid == AV_CODEC_ID_GIF);
    if (!is_img_codec) return 0;
    if (fmt->iformat && fmt->iformat->name) {
        if (strstr(fmt->iformat->name, "image2") || strstr(fmt->iformat->name, "jpeg_pipe") ||
            strstr(fmt->iformat->name, "png_pipe") || strstr(fmt->iformat->name, "webp_pipe") ||
            strstr(fmt->iformat->name, "bmp_pipe") || strstr(fmt->iformat->name, "tiff_pipe")) {
            return 1;
        }
    }
    if (st->nb_frames == 1) return 1;
    return 0;
}

int er_probe_media(const char *path, ErProbeInfo *out) {
    if (!path || !out) return -1;
    av_log_set_level(AV_LOG_ERROR);
    memset(out, 0, sizeof(*out));

    AVFormatContext *fmt = NULL;
    if (avformat_open_input(&fmt, path, NULL, NULL) < 0) return -1;
    if (avformat_find_stream_info(fmt, NULL) < 0) {
        avformat_close_input(&fmt);
        return -2;
    }

    int v_idx = av_find_best_stream(fmt, AVMEDIA_TYPE_VIDEO, -1, -1, NULL, 0);
    int a_idx = av_find_best_stream(fmt, AVMEDIA_TYPE_AUDIO, -1, -1, NULL, 0);

    // Ignore attached cover art on audio files (e.g. MP3/M4A album art)
    if (v_idx >= 0 && (fmt->streams[v_idx]->disposition & AV_DISPOSITION_ATTACHED_PIC)) {
        v_idx = -1;
    }

    if (a_idx >= 0) {
        out->has_audio = 1;
        out->audio_sample_rate = fmt->streams[a_idx]->codecpar->sample_rate;
    }

    double fmt_dur = fmt->duration > 0 ? (double)fmt->duration / (double)AV_TIME_BASE : 0.0;

    if (v_idx >= 0) {
        AVStream *vs = fmt->streams[v_idx];
        int still = is_still_image_stream(fmt, vs);
        out->kind = still ? 2 : 0;
        out->coded_width = vs->codecpar->width;
        out->coded_height = vs->codecpar->height;
        out->rotation_deg = detect_stream_rotation(vs);
        if (out->rotation_deg == 90 || out->rotation_deg == 270) {
            out->display_width = out->coded_height;
            out->display_height = out->coded_width;
        } else {
            out->display_width = out->coded_width;
            out->display_height = out->coded_height;
        }
        AVRational fr = av_guess_frame_rate(fmt, vs, NULL);
        out->fps = (!still && fr.num > 0 && fr.den > 0) ? av_q2d(fr) : 0.0;
        if (still) {
            out->duration_sec = 0.0;
        } else if (vs->duration > 0) {
            out->duration_sec = vs->duration * av_q2d(vs->time_base);
        } else {
            out->duration_sec = fmt_dur;
        }
        out->color_trc = (int)vs->codecpar->color_trc;
        out->color_primaries = (int)vs->codecpar->color_primaries;
        out->color_space = (int)vs->codecpar->color_space;
        out->color_range = (int)vs->codecpar->color_range;
        out->is_apple_log = detect_apple_log(fmt, vs);
        const AVPixFmtDescriptor *pdesc = av_pix_fmt_desc_get((enum AVPixelFormat)vs->codecpar->format);
        out->has_alpha = (pdesc && (pdesc->flags & AV_PIX_FMT_FLAG_ALPHA)) ? 1 : 0;
    } else if (a_idx >= 0) {
        AVStream *as = fmt->streams[a_idx];
        out->kind = 1;
        if (as->duration > 0) {
            out->duration_sec = as->duration * av_q2d(as->time_base);
        } else {
            out->duration_sec = fmt_dur;
        }
    } else {
        avformat_close_input(&fmt);
        return -3;
    }

    avformat_close_input(&fmt);
    return 0;
}

/// Decodes one video or still-image frame at `target_sec` into tightly packed RGBA8 of size `(out_w, out_h)`.
int er_grab_rgba_frame(
    const char *path,
    double target_sec,
    int out_w,
    int out_h,
    uint8_t *out_rgba
) {
    if (!path || !out_rgba || out_w <= 0 || out_h <= 0) return -1;
    ErVideoDecoder *d = er_video_open(path, 0);
    if (!d) return -1;

    int rc = -1;
    if (target_sec > 0.001) {
        er_video_seek_keyframe(d, target_sec);
    }

    double half_frame = 0.5 / (d->fps > 1.0 ? d->fps : 30.0);
    AVFrame *picked = NULL;
    for (int guard = 0; guard < 600; guard++) {
        AVFrame *cpu = NULL;
        double pts = 0.0;
        int st = step_raw_frame(d, &cpu, &pts);
        if (st <= 0) break;
        picked = cpu;
        if (pts + half_frame >= target_sec || target_sec <= 0.001) {
            break;
        }
        av_frame_unref(d->frame);
        av_frame_unref(d->sw_frame);
        picked = NULL;
    }

    if (picked) {
        enum AVPixelFormat src_fmt = (enum AVPixelFormat)picked->format;
        if (src_fmt == AV_PIX_FMT_YUVJ420P) src_fmt = AV_PIX_FMT_YUV420P;
        if (src_fmt == AV_PIX_FMT_YUVJ422P) src_fmt = AV_PIX_FMT_YUV422P;
        if (src_fmt == AV_PIX_FMT_YUVJ444P) src_fmt = AV_PIX_FMT_YUV444P;
        struct SwsContext *sws = sws_getContext(
            picked->width, picked->height, src_fmt,
            out_w, out_h, AV_PIX_FMT_RGBA,
            SWS_BILINEAR, NULL, NULL, NULL
        );
        if (sws) {
            uint8_t *dst[4] = { out_rgba, NULL, NULL, NULL };
            int dst_stride[4] = { out_w * 4, 0, 0, 0 };
            sws_scale(sws, (const uint8_t * const *)picked->data, picked->linesize, 0, picked->height, dst, dst_stride);
            sws_freeContext(sws);
            rc = 0;
        }
        av_frame_unref(d->frame);
        av_frame_unref(d->sw_frame);
    }

    er_video_close(d);
    return rc;
}
