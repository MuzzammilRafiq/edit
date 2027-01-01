#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/display.h>
#include <libavutil/imgutils.h>
#include <libavutil/mathematics.h>
#include <libavutil/opt.h>
#include <libswscale/swscale.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

enum {
    EDIT_FMT_BGRA = 0,
    EDIT_FMT_NV12 = 1,
    EDIT_FMT_YUV420P = 2,
};

static enum AVPixelFormat map_pix_fmt(int fmt) {
    switch (fmt) {
        case EDIT_FMT_NV12: return AV_PIX_FMT_NV12;
        case EDIT_FMT_YUV420P: return AV_PIX_FMT_YUV420P;
        default: return AV_PIX_FMT_BGRA;
    }
}

static int sws_cs_from_av(enum AVColorSpace cs) {
    switch (cs) {
        case AVCOL_SPC_BT709: return SWS_CS_ITU709;
        case AVCOL_SPC_FCC: return SWS_CS_FCC;
        case AVCOL_SPC_BT470BG:
        case AVCOL_SPC_SMPTE170M: return SWS_CS_ITU601;
        case AVCOL_SPC_SMPTE240M: return SWS_CS_SMPTE240M;
        case AVCOL_SPC_BT2020_NCL:
        case AVCOL_SPC_BT2020_CL: return SWS_CS_BT2020;
        default: return SWS_CS_ITU601;
    }
}

typedef struct EditDecoder {
    AVFormatContext *fmt_ctx;
    AVCodecContext *codec_ctx;
    int stream_idx;
    AVRational src_tb;
    AVRational out_tb;
    int64_t start_time_in_tb;
    int out_w;
    int out_h;
    enum AVPixelFormat out_fmt;
    int sws_flags;

    AVPacket *pkt;
    AVFrame *cur_frame;
    AVFrame *next_frame;
    int64_t cur_idx;
    int64_t next_idx;
    int has_cur;
    int has_next;
    int eof;

    struct SwsContext *sws;
    int sws_in_w;
    int sws_in_h;
    enum AVPixelFormat sws_in_fmt;
    int sws_in_cs;
    int sws_in_range;
} EditDecoder;

static int stream_has_rotation(const AVStream *st) {
#if LIBAVCODEC_VERSION_MAJOR >= 61
    const AVPacketSideData *sd = av_packet_side_data_get(
        st->codecpar->coded_side_data,
        st->codecpar->nb_coded_side_data,
        AV_PKT_DATA_DISPLAYMATRIX);
    if (sd && sd->size >= 9 * (int)sizeof(int32_t)) {
        double rot = av_display_rotation_get((const int32_t *)sd->data);
        if (isfinite(rot) && fabs(rot) > 0.01) {
            return 1;
        }
    }
#else
    (void)st;
#endif
    const AVDictionaryEntry *tag = av_dict_get(st->metadata, "rotate", NULL, 0);
    if (tag && tag->value) {
        double rot = atof(tag->value);
        if (fabs(rot) > 0.01) {
            return 1;
        }
    }
    return 0;
}

EditDecoder *edit_dec_open(
    const char *path,
    int rate_n,
    int rate_d,
    int out_w,
    int out_h,
    int out_fmt,
    int fast_scale,
    int threads
) {
    av_log_set_level(AV_LOG_QUIET);

    AVFormatContext *fmt_ctx = avformat_alloc_context();
    if (!fmt_ctx) {
        return NULL;
    }
    fmt_ctx->probesize = 256 * 1024;
    fmt_ctx->max_analyze_duration = 500000;
    if (avformat_open_input(&fmt_ctx, path, NULL, NULL) < 0) {
        return NULL;
    }
    if (avformat_find_stream_info(fmt_ctx, NULL) < 0) {
        avformat_close_input(&fmt_ctx);
        // Retry with full default probing for unusual containers.
        if (avformat_open_input(&fmt_ctx, path, NULL, NULL) < 0) {
            return NULL;
        }
        if (avformat_find_stream_info(fmt_ctx, NULL) < 0) {
            avformat_close_input(&fmt_ctx);
            return NULL;
        }
    }

    int stream_idx = av_find_best_stream(fmt_ctx, AVMEDIA_TYPE_VIDEO, -1, -1, NULL, 0);
    if (stream_idx < 0) {
        avformat_close_input(&fmt_ctx);
        return NULL;
    }

    AVStream *st = fmt_ctx->streams[stream_idx];
    if (stream_has_rotation(st)) {
        avformat_close_input(&fmt_ctx);
        return NULL;
    }

    // Discard non-video streams to avoid demuxing audio packets unnecessarily.
    for (unsigned i = 0; i < fmt_ctx->nb_streams; i++) {
        if ((int)i != stream_idx) {
            fmt_ctx->streams[i]->discard = AVDISCARD_ALL;
        }
    }

    const AVCodec *codec = avcodec_find_decoder(st->codecpar->codec_id);
    if (!codec) {
        avformat_close_input(&fmt_ctx);
        return NULL;
    }

    AVCodecContext *codec_ctx = avcodec_alloc_context3(codec);
    if (!codec_ctx) {
        avformat_close_input(&fmt_ctx);
        return NULL;
    }
    if (avcodec_parameters_to_context(codec_ctx, st->codecpar) < 0) {
        avcodec_free_context(&codec_ctx);
        avformat_close_input(&fmt_ctx);
        return NULL;
    }
    codec_ctx->thread_count = threads > 0 ? threads : 0;
    codec_ctx->thread_type = FF_THREAD_FRAME | FF_THREAD_SLICE;

    if (avcodec_open2(codec_ctx, codec, NULL) < 0) {
        avcodec_free_context(&codec_ctx);
        avformat_close_input(&fmt_ctx);
        return NULL;
    }

    EditDecoder *d = (EditDecoder *)calloc(1, sizeof(EditDecoder));
    if (!d) {
        avcodec_free_context(&codec_ctx);
        avformat_close_input(&fmt_ctx);
        return NULL;
    }
    d->fmt_ctx = fmt_ctx;
    d->codec_ctx = codec_ctx;
    d->stream_idx = stream_idx;
    d->src_tb = st->time_base;
    d->out_tb = (AVRational){ rate_d, rate_n };
    if (fmt_ctx->start_time != AV_NOPTS_VALUE) {
        d->start_time_in_tb = av_rescale_q(fmt_ctx->start_time, AV_TIME_BASE_Q, st->time_base);
    } else if (st->start_time != AV_NOPTS_VALUE) {
        d->start_time_in_tb = st->start_time;
    } else {
        d->start_time_in_tb = 0;
    }
    d->out_w = out_w;
    d->out_h = out_h;
    d->out_fmt = map_pix_fmt(out_fmt);
    d->sws_flags = fast_scale ? SWS_FAST_BILINEAR : SWS_BICUBIC;

    d->pkt = av_packet_alloc();
    d->cur_frame = av_frame_alloc();
    d->next_frame = av_frame_alloc();
    if (!d->pkt || !d->cur_frame || !d->next_frame) {
        av_packet_free(&d->pkt);
        av_frame_free(&d->cur_frame);
        av_frame_free(&d->next_frame);
        avcodec_free_context(&codec_ctx);
        avformat_close_input(&fmt_ctx);
        free(d);
        return NULL;
    }
    d->sws_in_fmt = AV_PIX_FMT_NONE;
    return d;
}

void edit_dec_close(EditDecoder *d) {
    if (!d) return;
    if (d->sws) sws_freeContext(d->sws);
    av_packet_free(&d->pkt);
    av_frame_free(&d->cur_frame);
    av_frame_free(&d->next_frame);
    avcodec_free_context(&d->codec_ctx);
    avformat_close_input(&d->fmt_ctx);
    free(d);
}

static int64_t frame_to_index(const EditDecoder *d, const AVFrame *f) {
    int64_t pts = f->best_effort_timestamp;
    if (pts == AV_NOPTS_VALUE) {
        pts = f->pts;
    }
    if (pts == AV_NOPTS_VALUE) {
        return d->has_cur ? d->cur_idx + 1 : 0;
    }
    int64_t zeroed = pts - d->start_time_in_tb;
    return av_rescale_q_rnd(zeroed, d->src_tb, d->out_tb,
                            (enum AVRounding)(AV_ROUND_NEAR_INF | AV_ROUND_PASS_MINMAX));
}

// Decode next raw video frame into dst. Returns 1 on frame, 0 on EOF, <0 on error.
static int decode_one(EditDecoder *d, AVFrame *dst) {
    while (1) {
        int ret = avcodec_receive_frame(d->codec_ctx, dst);
        if (ret == 0) {
            return 1;
        }
        if (ret == AVERROR_EOF) {
            return 0;
        }
        if (ret != AVERROR(EAGAIN)) {
            return -1;
        }

        if (d->eof) {
            return 0;
        }

        while (1) {
            ret = av_read_frame(d->fmt_ctx, d->pkt);
            if (ret == AVERROR_EOF) {
                d->eof = 1;
                avcodec_send_packet(d->codec_ctx, NULL);
                break;
            }
            if (ret < 0) {
                return -1;
            }
            if (d->pkt->stream_index != d->stream_idx) {
                av_packet_unref(d->pkt);
                continue;
            }
            ret = avcodec_send_packet(d->codec_ctx, d->pkt);
            av_packet_unref(d->pkt);
            if (ret < 0 && ret != AVERROR(EAGAIN)) {
                return -1;
            }
            break;
        }
    }
}

static int seek_before(EditDecoder *d, int64_t target_idx, double backoff_sec) {
    double target_sec = (double)target_idx * (double)d->out_tb.num / (double)d->out_tb.den - backoff_sec;
    if (target_sec < 0.0) target_sec = 0.0;
    int64_t ts = d->start_time_in_tb + (int64_t)llround(target_sec / av_q2d(d->src_tb));
    if (av_seek_frame(d->fmt_ctx, d->stream_idx, ts, AVSEEK_FLAG_BACKWARD) < 0) {
        // Fallback seek to beginning
        if (av_seek_frame(d->fmt_ctx, d->stream_idx, d->start_time_in_tb, AVSEEK_FLAG_BACKWARD) < 0) {
            return -1;
        }
    }
    avcodec_flush_buffers(d->codec_ctx);
    d->has_cur = 0;
    d->has_next = 0;
    d->eof = 0;
    return 0;
}

static int ensure_frame(EditDecoder *d, int64_t target_idx) {
    // Exact cache hit: cur_frame covers [cur_idx, next_idx)
    if (d->has_cur && target_idx >= d->cur_idx) {
        if (d->has_next && target_idx < d->next_idx) {
            return 0;
        }
        if (!d->has_next && d->eof) {
            return 0;
        }
    }

    // Decide whether we need to seek
    int need_seek = 0;
    if (!d->has_cur && !d->has_next) {
        if (target_idx > 24) need_seek = 1;
    } else {
        int64_t ref = d->has_next ? d->next_idx : d->cur_idx;
        if (target_idx < d->cur_idx || target_idx > ref + 40) {
            need_seek = 1;
        }
    }

    if (need_seek) {
        const double backoffs[4] = { 0.0, 0.5, 2.5, 1e9 };
        for (int attempt = 0; attempt < 4; attempt++) {
            if (seek_before(d, target_idx, backoffs[attempt]) < 0) {
                return -1;
            }
            int r = decode_one(d, d->cur_frame);
            if (r <= 0) {
                if (attempt == 3) return -1;
                continue;
            }
            d->cur_idx = frame_to_index(d, d->cur_frame);
            d->has_cur = 1;
            if (d->cur_idx <= target_idx || attempt == 3) {
                break;
            }
        }
    }

    // Prime cur_frame if empty
    if (!d->has_cur) {
        int r = decode_one(d, d->cur_frame);
        if (r <= 0) return -1;
        d->cur_idx = frame_to_index(d, d->cur_frame);
        d->has_cur = 1;
    }

    // If we already have next_frame and target_idx >= next_idx, promote next -> cur
    while (d->has_next && target_idx >= d->next_idx) {
        AVFrame *tmp = d->cur_frame;
        d->cur_frame = d->next_frame;
        d->next_frame = tmp;
        d->cur_idx = d->next_idx;
        d->has_next = 0;
    }

    // Advance until cur_idx >= target_idx or next_idx > target_idx (matching fps=round=near)
    while (1) {
        if (d->has_next && target_idx < d->next_idx) {
            break;
        }
        // Fast path: if cur_idx == target_idx and target matches CFR, we still check if
        // another decoded frame rounds to the exact same index (rare VFR) ONLY if needed;
        // actually for CFR where every frame increments by 1, peeking one ahead guarantees
        // exact fps=round=near semantics (last frame with rounded_pts <= target_idx wins!).
        // Wait: peeking next_frame on frame N means frame N+1 is ALREADY decoded for the next call!
        // Zero wasted decodes on sequential playback!
        int r = decode_one(d, d->next_frame);
        if (r < 0) return -1;
        if (r == 0) {
            // EOF: hold cur_frame (eof_action=pass)
            d->has_next = 0;
            break;
        }
        d->next_idx = frame_to_index(d, d->next_frame);
        d->has_next = 1;
        if (d->next_idx <= target_idx) {
            AVFrame *tmp = d->cur_frame;
            d->cur_frame = d->next_frame;
            d->next_frame = tmp;
            d->cur_idx = d->next_idx;
            d->has_next = 0;
        } else {
            break;
        }
    }

    return 0;
}

static int ensure_sws(EditDecoder *d, const AVFrame *f) {
    int in_w = f->width;
    int in_h = f->height;
    enum AVPixelFormat in_fmt = (enum AVPixelFormat)f->format;
    int in_cs = sws_cs_from_av(f->colorspace);
    int in_range = (f->color_range == AVCOL_RANGE_JPEG) ? 1 : 0;

    if (d->sws && d->sws_in_w == in_w && d->sws_in_h == in_h &&
        d->sws_in_fmt == in_fmt && d->sws_in_cs == in_cs && d->sws_in_range == in_range) {
        return 0;
    }

    // Resize inserts once, directly from the source. Avoid point-like sampling
    // when reducing a detailed moving picture to a small rectangle.
    int flags = d->sws_flags;
    if (d->out_fmt == AV_PIX_FMT_BGRA && (d->out_w < in_w || d->out_h < in_h)) {
        flags = flags == SWS_FAST_BILINEAR ? SWS_AREA
            : SWS_LANCZOS | SWS_ACCURATE_RND | SWS_FULL_CHR_H_INT;
    }
    d->sws = sws_getCachedContext(
        d->sws,
        in_w, in_h, in_fmt,
        d->out_w, d->out_h, d->out_fmt,
        flags, NULL, NULL, NULL);
    if (!d->sws) return -1;

    const int *inv_table = sws_getCoefficients(in_cs);
    // Output YUV/NV12 uses BT.601 limited range to match FFmpeg untagged swscale & WebGL shader.
    const int *table = sws_getCoefficients(SWS_CS_ITU601);
    int dst_range = (d->out_fmt == AV_PIX_FMT_BGRA) ? 1 : 0;
    sws_setColorspaceDetails(d->sws, inv_table, in_range, table, dst_range, 0, 1 << 16, 1 << 16);

    d->sws_in_w = in_w;
    d->sws_in_h = in_h;
    d->sws_in_fmt = in_fmt;
    d->sws_in_cs = in_cs;
    d->sws_in_range = in_range;
    return 0;
}

int edit_dec_read(EditDecoder *d, int64_t target_idx, uint8_t *out_buf, int out_stride) {
    if (!d || !out_buf) return -1;
    if (ensure_frame(d, target_idx) < 0) return -1;
    AVFrame *f = d->cur_frame;
    if (ensure_sws(d, f) < 0) return -1;

    uint8_t *dst_data[4] = { NULL, NULL, NULL, NULL };
    int dst_linesize[4] = { 0, 0, 0, 0 };

    if (d->out_fmt == AV_PIX_FMT_BGRA) {
        dst_data[0] = out_buf;
        dst_linesize[0] = out_stride;
    } else if (d->out_fmt == AV_PIX_FMT_NV12) {
        dst_data[0] = out_buf;
        dst_data[1] = out_buf + (size_t)d->out_w * (size_t)d->out_h;
        dst_linesize[0] = d->out_w;
        dst_linesize[1] = d->out_w;
    } else { // YUV420P
        size_t y_size = (size_t)d->out_w * (size_t)d->out_h;
        size_t uv_size = y_size / 4;
        dst_data[0] = out_buf;
        dst_data[1] = out_buf + y_size;
        dst_data[2] = out_buf + y_size + uv_size;
        dst_linesize[0] = d->out_w;
        dst_linesize[1] = d->out_w / 2;
        dst_linesize[2] = d->out_w / 2;
    }

    int h = sws_scale(
        d->sws,
        (const uint8_t *const *)f->data,
        f->linesize,
        0,
        f->height,
        dst_data,
        dst_linesize);
    return (h == d->out_h) ? 0 : -1;
}

typedef struct EditConv {
    struct SwsContext *sws;
    int w;
    int h;
    enum AVPixelFormat dst_fmt;
} EditConv;

EditConv *edit_conv_create(int w, int h, int dst_fmt) {
    EditConv *c = (EditConv *)calloc(1, sizeof(EditConv));
    if (!c) return NULL;
    c->w = w;
    c->h = h;
    c->dst_fmt = map_pix_fmt(dst_fmt);
    c->sws = sws_getContext(
        w, h, AV_PIX_FMT_BGRA,
        w, h, c->dst_fmt,
        SWS_FAST_BILINEAR, NULL, NULL, NULL);
    if (!c->sws) {
        free(c);
        return NULL;
    }
    const int *table = sws_getCoefficients(SWS_CS_ITU601);
    sws_setColorspaceDetails(c->sws, table, 1, table, 0, 0, 1 << 16, 1 << 16);
    return c;
}

void edit_conv_free(EditConv *c) {
    if (!c) return;
    if (c->sws) sws_freeContext(c->sws);
    free(c);
}

int edit_conv_bgra(EditConv *c, const uint8_t *bgra, int bgra_stride, uint8_t *dst) {
    if (!c || !bgra || !dst) return -1;
    const uint8_t *src_data[4] = { bgra, NULL, NULL, NULL };
    int src_linesize[4] = { bgra_stride, 0, 0, 0 };
    uint8_t *dst_data[4] = { NULL, NULL, NULL, NULL };
    int dst_linesize[4] = { 0, 0, 0, 0 };

    if (c->dst_fmt == AV_PIX_FMT_NV12) {
        dst_data[0] = dst;
        dst_data[1] = dst + (size_t)c->w * (size_t)c->h;
        dst_linesize[0] = c->w;
        dst_linesize[1] = c->w;
    } else { // YUV420P
        size_t y_size = (size_t)c->w * (size_t)c->h;
        size_t uv_size = y_size / 4;
        dst_data[0] = dst;
        dst_data[1] = dst + y_size;
        dst_data[2] = dst + y_size + uv_size;
        dst_linesize[0] = c->w;
        dst_linesize[1] = c->w / 2;
        dst_linesize[2] = c->w / 2;
    }

    int h = sws_scale(c->sws, src_data, src_linesize, 0, c->h, dst_data, dst_linesize);
    return (h == c->h) ? 0 : -1;
}
