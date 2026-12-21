// LGPL FFmpeg 9.1 hardware-accelerated MP4 (H.264/HEVC + AAC) muxer/encoder shim for EditMW.
// Uses only LGPL & hardware encoders: nvenc / qsv / amf / mf / libopenh264 / libkvazaar / aac.

#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/audio_fifo.h>
#include <libavutil/channel_layout.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

typedef struct ErExportWriter {
    AVFormatContext *fmt;
    AVStream *v_stream;
    AVCodecContext *v_enc;
    AVFrame *v_frame;
    struct SwsContext *sws;
    int width;
    int height;

    int has_audio;
    AVStream *a_stream;
    AVCodecContext *a_enc;
    AVFrame *a_frame;
    struct SwrContext *swr;
    AVAudioFifo *fifo;
    int64_t audio_pts;
    int a_frame_size;

    AVPacket *pkt;
    char encoder_name[64];
} ErExportWriter;

static int flush_encoder_packets(AVFormatContext *fmt, AVCodecContext *enc, AVStream *st, AVPacket *pkt) {
    for (;;) {
        int ret = avcodec_receive_packet(enc, pkt);
        if (ret == AVERROR(EAGAIN) || ret == AVERROR_EOF) {
            return 0;
        }
        if (ret < 0) {
            return ret;
        }
        av_packet_rescale_ts(pkt, enc->time_base, st->time_base);
        pkt->stream_index = st->index;
        ret = av_interleaved_write_frame(fmt, pkt);
        av_packet_unref(pkt);
        if (ret < 0) {
            return ret;
        }
    }
}

static enum AVPixelFormat pick_video_pix_fmt(const AVCodec *codec) {
    const enum AVPixelFormat *fmts = NULL;
    int num = 0;
    if (avcodec_get_supported_config(NULL, codec, AV_CODEC_CONFIG_PIX_FORMAT, 0,
                                     (const void **)&fmts, &num) >= 0 && fmts && num > 0) {
        // Prefer NV12 for hardware encoders, then YUV420P
        for (int i = 0; i < num; i++) {
            if (fmts[i] == AV_PIX_FMT_NV12) return AV_PIX_FMT_NV12;
        }
        for (int i = 0; i < num; i++) {
            if (fmts[i] == AV_PIX_FMT_YUV420P) return AV_PIX_FMT_YUV420P;
        }
        return fmts[0];
    }
    return AV_PIX_FMT_YUV420P;
}

static enum AVSampleFormat pick_audio_sample_fmt(const AVCodec *codec) {
    const enum AVSampleFormat *fmts = NULL;
    int num = 0;
    if (avcodec_get_supported_config(NULL, codec, AV_CODEC_CONFIG_SAMPLE_FORMAT, 0,
                                     (const void **)&fmts, &num) >= 0 && fmts && num > 0) {
        for (int i = 0; i < num; i++) {
            if (fmts[i] == AV_SAMPLE_FMT_FLTP) return AV_SAMPLE_FMT_FLTP;
        }
        for (int i = 0; i < num; i++) {
            if (fmts[i] == AV_SAMPLE_FMT_S16) return AV_SAMPLE_FMT_S16;
        }
        return fmts[0];
    }
    return AV_SAMPLE_FMT_FLTP;
}

static AVCodecContext *try_open_video_encoder(
    const char *name,
    int width,
    int height,
    int fps_num,
    int fps_den,
    int hdr_hlg,
    int64_t bitrate,
    int global_header
) {
    const AVCodec *codec = avcodec_find_encoder_by_name(name);
    if (!codec) return NULL;

    AVCodecContext *ctx = avcodec_alloc_context3(codec);
    if (!ctx) return NULL;

    ctx->width = width;
    ctx->height = height;
    ctx->time_base = (AVRational){ fps_den, fps_num };
    ctx->framerate = (AVRational){ fps_num, fps_den };
    ctx->gop_size = fps_num / (fps_den > 0 ? fps_den : 1);
    if (ctx->gop_size < 12) ctx->gop_size = 30;
    ctx->max_b_frames = 0;
    ctx->bit_rate = bitrate > 200000 ? bitrate : 4000000;
    ctx->pix_fmt = pick_video_pix_fmt(codec);

    if (hdr_hlg) {
        ctx->color_primaries = AVCOL_PRI_BT2020;
        ctx->color_trc = AVCOL_TRC_ARIB_STD_B67;
        ctx->colorspace = AVCOL_SPC_BT2020_NCL;
    } else {
        ctx->color_primaries = AVCOL_PRI_BT709;
        ctx->color_trc = AVCOL_TRC_BT709;
        ctx->colorspace = AVCOL_SPC_BT709;
    }
    ctx->color_range = AVCOL_RANGE_MPEG;

    if (global_header) {
        ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    }

    AVDictionary *opts = NULL;
    if (strstr(name, "nvenc")) {
        av_dict_set(&opts, "preset", "p4", 0);
        av_dict_set(&opts, "rc", "vbr", 0);
    } else if (strstr(name, "openh264")) {
        av_dict_set(&opts, "profile", "high", 0);
    }

    int rc = avcodec_open2(ctx, codec, &opts);
    av_dict_free(&opts);
    if (rc < 0) {
        avcodec_free_context(&ctx);
        return NULL;
    }
    return ctx;
}

ErExportWriter *er_export_open_mp4(
    const char *path,
    int width,
    int height,
    int fps_num,
    int fps_den,
    int codec_hevc,
    int hdr_hlg,
    int64_t video_bitrate,
    int include_audio,
    int64_t audio_bitrate,
    char *out_encoder_name,
    int out_encoder_cap
) {
    if (!path || width < 16 || height < 16 || fps_num <= 0 || fps_den <= 0) {
        return NULL;
    }
    av_log_set_level(AV_LOG_ERROR);

    ErExportWriter *w = (ErExportWriter *)calloc(1, sizeof(ErExportWriter));
    if (!w) return NULL;
    w->width = width;
    w->height = height;

    if (avformat_alloc_output_context2(&w->fmt, NULL, "mp4", path) < 0 || !w->fmt) {
        goto fail;
    }
    int global_header = (w->fmt->oformat->flags & AVFMT_GLOBALHEADER) != 0;

    // 1. Open video encoder using LGPL HW-first fallback chain
    const char *h264_chain[] = { "h264_nvenc", "h264_qsv", "h264_amf", "h264_mf", "libopenh264", NULL };
    const char *hevc_chain[] = { "hevc_nvenc", "hevc_qsv", "hevc_amf", "hevc_mf", "libkvazaar", "h264_nvenc", "libopenh264", NULL };
    const char **chain = codec_hevc ? hevc_chain : h264_chain;

    for (int i = 0; chain[i] != NULL; i++) {
        w->v_enc = try_open_video_encoder(
            chain[i], width, height, fps_num, fps_den, hdr_hlg, video_bitrate, global_header
        );
        if (w->v_enc) {
            snprintf(w->encoder_name, sizeof(w->encoder_name), "%s", chain[i]);
            break;
        }
    }
    if (!w->v_enc) goto fail;

    if (out_encoder_name && out_encoder_cap > 0) {
        snprintf(out_encoder_name, (size_t)out_encoder_cap, "%s", w->encoder_name);
    }

    w->v_stream = avformat_new_stream(w->fmt, NULL);
    if (!w->v_stream) goto fail;
    w->v_stream->time_base = w->v_enc->time_base;
    w->v_stream->avg_frame_rate = w->v_enc->framerate;
    if (avcodec_parameters_from_context(w->v_stream->codecpar, w->v_enc) < 0) goto fail;
    if (w->v_enc->codec_id == AV_CODEC_ID_HEVC) {
        w->v_stream->codecpar->codec_tag = MKTAG('h', 'v', 'c', '1');
    }

    w->v_frame = av_frame_alloc();
    if (!w->v_frame) goto fail;
    w->v_frame->format = w->v_enc->pix_fmt;
    w->v_frame->width = width;
    w->v_frame->height = height;
    if (av_frame_get_buffer(w->v_frame, 32) < 0) goto fail;

    w->sws = sws_getContext(
        width, height, AV_PIX_FMT_RGBA,
        width, height, w->v_enc->pix_fmt,
        SWS_BILINEAR, NULL, NULL, NULL
    );
    if (!w->sws) goto fail;
    // Configure RGBA -> BT.709 (or BT.2020) limited-range YUV matrix
    const int *dst_coeff = sws_getCoefficients(hdr_hlg ? SWS_CS_BT2020 : SWS_CS_ITU709);
    const int *src_coeff = sws_getCoefficients(SWS_CS_DEFAULT);
    sws_setColorspaceDetails(w->sws, src_coeff, 1, dst_coeff, 0, 0, 1 << 16, 1 << 16);

    // 2. Optional AAC stereo 48 kHz audio stream
    if (include_audio) {
        const AVCodec *acodec = avcodec_find_encoder_by_name("aac");
        if (!acodec) acodec = avcodec_find_encoder(AV_CODEC_ID_AAC);
        if (!acodec) goto fail;

        w->a_enc = avcodec_alloc_context3(acodec);
        if (!w->a_enc) goto fail;
        w->a_enc->sample_rate = 48000;
        AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
        av_channel_layout_copy(&w->a_enc->ch_layout, &stereo);
        w->a_enc->sample_fmt = pick_audio_sample_fmt(acodec);
        w->a_enc->bit_rate = audio_bitrate > 64000 ? audio_bitrate : 256000;
        w->a_enc->time_base = (AVRational){ 1, 48000 };
        if (global_header) {
            w->a_enc->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
        }
        if (avcodec_open2(w->a_enc, acodec, NULL) < 0) goto fail;

        w->a_stream = avformat_new_stream(w->fmt, NULL);
        if (!w->a_stream) goto fail;
        w->a_stream->time_base = w->a_enc->time_base;
        if (avcodec_parameters_from_context(w->a_stream->codecpar, w->a_enc) < 0) goto fail;

        w->a_frame_size = w->a_enc->frame_size > 0 ? w->a_enc->frame_size : 1024;
        w->a_frame = av_frame_alloc();
        if (!w->a_frame) goto fail;
        w->a_frame->nb_samples = w->a_frame_size;
        w->a_frame->format = w->a_enc->sample_fmt;
        w->a_frame->sample_rate = 48000;
        av_channel_layout_copy(&w->a_frame->ch_layout, &w->a_enc->ch_layout);
        if (av_frame_get_buffer(w->a_frame, 0) < 0) goto fail;

        if (swr_alloc_set_opts2(
                &w->swr,
                &w->a_enc->ch_layout,
                w->a_enc->sample_fmt,
                48000,
                &stereo,
                AV_SAMPLE_FMT_FLT,
                48000,
                0,
                NULL) < 0 || !w->swr) {
            goto fail;
        }
        if (swr_init(w->swr) < 0) goto fail;

        w->fifo = av_audio_fifo_alloc(w->a_enc->sample_fmt, 2, w->a_frame_size * 4);
        if (!w->fifo) goto fail;
        w->has_audio = 1;
    }

    w->pkt = av_packet_alloc();
    if (!w->pkt) goto fail;

    if (!(w->fmt->oformat->flags & AVFMT_NOFILE)) {
        if (avio_open(&w->fmt->pb, path, AVIO_FLAG_WRITE) < 0) goto fail;
    }

    AVDictionary *mux_opts = NULL;
    av_dict_set(&mux_opts, "movflags", "+faststart", 0);
    int hdr_rc = avformat_write_header(w->fmt, &mux_opts);
    av_dict_free(&mux_opts);
    if (hdr_rc < 0) goto fail;

    return w;

fail:
    if (w) {
        if (w->pkt) av_packet_free(&w->pkt);
        if (w->fifo) av_audio_fifo_free(w->fifo);
        if (w->swr) swr_free(&w->swr);
        if (w->a_frame) av_frame_free(&w->a_frame);
        if (w->a_enc) avcodec_free_context(&w->a_enc);
        if (w->sws) sws_freeContext(w->sws);
        if (w->v_frame) av_frame_free(&w->v_frame);
        if (w->v_enc) avcodec_free_context(&w->v_enc);
        if (w->fmt) {
            if (!(w->fmt->oformat->flags & AVFMT_NOFILE) && w->fmt->pb) {
                avio_closep(&w->fmt->pb);
            }
            avformat_free_context(w->fmt);
        }
        free(w);
    }
    return NULL;
}

int er_export_write_video_rgba(ErExportWriter *w, const uint8_t *rgba, int64_t frame_index) {
    if (!w || !rgba) return -1;
    if (av_frame_make_writable(w->v_frame) < 0) return -2;

    const uint8_t *src_slices[1] = { rgba };
    int src_stride[1] = { w->width * 4 };
    sws_scale(w->sws, src_slices, src_stride, 0, w->height, w->v_frame->data, w->v_frame->linesize);
    w->v_frame->pts = frame_index;

    int ret = avcodec_send_frame(w->v_enc, w->v_frame);
    if (ret < 0) return ret;
    return flush_encoder_packets(w->fmt, w->v_enc, w->v_stream, w->pkt);
}

static int drain_audio_fifo(ErExportWriter *w, int flush_partial) {
    while (av_audio_fifo_size(w->fifo) >= w->a_frame_size ||
           (flush_partial && av_audio_fifo_size(w->fifo) > 0)) {
        int nb = av_audio_fifo_size(w->fifo);
        if (nb > w->a_frame_size) nb = w->a_frame_size;

        if (av_frame_make_writable(w->a_frame) < 0) return -1;
        w->a_frame->nb_samples = nb;
        if (av_audio_fifo_read(w->fifo, (void **)w->a_frame->data, nb) < nb) return -2;
        w->a_frame->pts = w->audio_pts;
        w->audio_pts += nb;

        int ret = avcodec_send_frame(w->a_enc, w->a_frame);
        if (ret < 0) return ret;
        ret = flush_encoder_packets(w->fmt, w->a_enc, w->a_stream, w->pkt);
        if (ret < 0) return ret;
    }
    return 0;
}

int er_export_write_audio_f32(ErExportWriter *w, const float *interleaved_stereo, int num_frames) {
    if (!w || !w->has_audio || !interleaved_stereo || num_frames <= 0) return 0;

    uint8_t **converted = NULL;
    int linesize = 0;
    if (av_samples_alloc_array_and_samples(
            &converted, &linesize, 2, num_frames, w->a_enc->sample_fmt, 0) < 0) {
        return -1;
    }

    const uint8_t *in_ptr[1] = { (const uint8_t *)interleaved_stereo };
    int out_samples = swr_convert(w->swr, converted, num_frames, in_ptr, num_frames);
    int rc = 0;
    if (out_samples > 0) {
        if (av_audio_fifo_realloc(w->fifo, av_audio_fifo_size(w->fifo) + out_samples) < 0) {
            rc = -2;
        } else {
            av_audio_fifo_write(w->fifo, (void **)converted, out_samples);
            rc = drain_audio_fifo(w, 0);
        }
    }
    if (converted) {
        av_freep(&converted[0]);
        av_freep(&converted);
    }
    return rc;
}

int er_export_finish(ErExportWriter *w) {
    if (!w) return -1;
    int rc = 0;

    // Flush video
    if (avcodec_send_frame(w->v_enc, NULL) >= 0) {
        int vr = flush_encoder_packets(w->fmt, w->v_enc, w->v_stream, w->pkt);
        if (vr < 0) rc = vr;
    }

    // Flush audio
    if (w->has_audio) {
        int ar = drain_audio_fifo(w, 1);
        if (ar < 0 && rc == 0) rc = ar;
        if (avcodec_send_frame(w->a_enc, NULL) >= 0) {
            ar = flush_encoder_packets(w->fmt, w->a_enc, w->a_stream, w->pkt);
            if (ar < 0 && rc == 0) rc = ar;
        }
    }

    if (av_write_trailer(w->fmt) < 0 && rc == 0) {
        rc = -10;
    }

    if (w->pkt) av_packet_free(&w->pkt);
    if (w->fifo) av_audio_fifo_free(w->fifo);
    if (w->swr) swr_free(&w->swr);
    if (w->a_frame) av_frame_free(&w->a_frame);
    if (w->a_enc) avcodec_free_context(&w->a_enc);
    if (w->sws) sws_freeContext(w->sws);
    if (w->v_frame) av_frame_free(&w->v_frame);
    if (w->v_enc) avcodec_free_context(&w->v_enc);
    if (w->fmt) {
        if (!(w->fmt->oformat->flags & AVFMT_NOFILE) && w->fmt->pb) {
            avio_closep(&w->fmt->pb);
        }
        avformat_free_context(w->fmt);
    }
    free(w);
    return rc;
}

void er_export_abort(ErExportWriter *w) {
    if (!w) return;
    if (w->pkt) av_packet_free(&w->pkt);
    if (w->fifo) av_audio_fifo_free(w->fifo);
    if (w->swr) swr_free(&w->swr);
    if (w->a_frame) av_frame_free(&w->a_frame);
    if (w->a_enc) avcodec_free_context(&w->a_enc);
    if (w->sws) sws_freeContext(w->sws);
    if (w->v_frame) av_frame_free(&w->v_frame);
    if (w->v_enc) avcodec_free_context(&w->v_enc);
    if (w->fmt) {
        if (!(w->fmt->oformat->flags & AVFMT_NOFILE) && w->fmt->pb) {
            avio_closep(&w->fmt->pb);
        }
        avformat_free_context(w->fmt);
    }
    free(w);
}
