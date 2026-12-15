#pragma once
#include "nvenc.h"
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <codecapi.h>

inline com_ptr<IMFMediaType> mediaType(GUID major, GUID subtype) {
    com_ptr<IMFMediaType> type;
    check_hresult(MFCreateMediaType(type.put()));
    check_hresult(type->SetGUID(MF_MT_MAJOR_TYPE, major));
    check_hresult(type->SetGUID(MF_MT_SUBTYPE, subtype));
    return type;
}

class Movie {
    const Display& d;
    com_ptr<IMFSinkWriter> writer;
    com_ptr<IMFDXGIDeviceManager> manager;
    DWORD video{}, audio{};
    std::unique_ptr<NvEncoder> nv;
    std::unique_ptr<Converter> converter;
    com_ptr<IMFSample> pending;
    Tick pendingTime = 0;

    void addAudio() {
        auto aac = mediaType(MFMediaType_Audio, MFAudioFormat_AAC);
        auto pcm = mediaType(MFMediaType_Audio, MFAudioFormat_PCM);
        for (auto& t : {aac, pcm}) {
            check_hresult(t->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 16));
            check_hresult(t->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000));
            check_hresult(t->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, 2));
        }
        check_hresult(aac->SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24000));
        check_hresult(pcm->SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192000));
        check_hresult(pcm->SetUINT32(MF_MT_AUDIO_BLOCK_ALIGNMENT, 4));
        check_hresult(writer->AddStream(aac.get(), &audio));
        check_hresult(writer->SetInputMediaType(audio, pcm.get(), nullptr));
    }

    void format(IMFMediaType* type) {
        check_hresult(MFSetAttributeSize(type, MF_MT_FRAME_SIZE, d.width, d.height));
        check_hresult(MFSetAttributeRatio(type, MF_MT_FRAME_RATE, d.fps, 1));
        check_hresult(MFSetAttributeRatio(type, MF_MT_PIXEL_ASPECT_RATIO, 1, 1));
        check_hresult(type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
        check_hresult(type->SetUINT32(MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235));
        check_hresult(type->SetUINT32(MF_MT_VIDEO_PRIMARIES, hdr ? MFVideoPrimaries_BT2020 : MFVideoPrimaries_BT709));
        check_hresult(type->SetUINT32(MF_MT_TRANSFER_FUNCTION, hdr ? MFVideoTransFunc_2084 : MFVideoTransFunc_709));
        check_hresult(type->SetUINT32(MF_MT_YUV_MATRIX, hdr ? MFVideoTransferMatrix_BT2020_10 : MFVideoTransferMatrix_BT709));
    }

    void write(DWORD stream, const void* data, DWORD size, Tick time, Tick duration, bool key) {
        com_ptr<IMFMediaBuffer> buffer;
        check_hresult(MFCreateMemoryBuffer(size, buffer.put()));
        BYTE* p;
        check_hresult(buffer->Lock(&p, nullptr, nullptr));
        memcpy(p, data, size);
        check_hresult(buffer->Unlock());
        check_hresult(buffer->SetCurrentLength(size));
        com_ptr<IMFSample> s;
        check_hresult(MFCreateSample(s.put()));
        check_hresult(s->AddBuffer(buffer.get()));
        check_hresult(s->SetSampleTime(time));
        check_hresult(s->SetSampleDuration(duration));
        if (key) check_hresult(s->SetUINT32(MFSampleExtension_CleanPoint, TRUE));
        check_hresult(writer->WriteSample(stream, s.get()));
    }

    void drain(Tick end) {
        if (nv) {
            nv->receive(end, [this](const void* p, DWORD n, Tick t, Tick dur, bool key) {
                write(video, p, n, t, dur, key);
            });
        } else if (pending) {
            check_hresult(pending->SetSampleDuration(std::max<Tick>(1, end - pendingTime)));
            check_hresult(writer->WriteSample(video, pending.get()));
            pending = nullptr;
        }
    }

public:
    bool hdr = false;
    explicit Movie(const Display& display) : d(display) {}
    bool native() const { return nv != nullptr; }

    void open(const wchar_t* file, bool keepHdr, bool sound, bool useNv) {
        hdr = d.hdr && keepHdr && useNv;
        if (useNv) {
            nv = std::make_unique<NvEncoder>(d);
            nv->open(hdr);
        }
        converter = std::make_unique<Converter>(d, hdr);
        com_ptr<IMFAttributes> attrs;
        check_hresult(MFCreateAttributes(attrs.put(), 4));
        check_hresult(attrs->SetUINT32(MF_SINK_WRITER_DISABLE_THROTTLING, TRUE));
        if (!nv) {
            UINT token;
            check_hresult(MFCreateDXGIDeviceManager(&token, manager.put()));
            check_hresult(manager->ResetDevice(d.device.get(), token));
            check_hresult(attrs->SetUnknown(MF_SINK_WRITER_D3D_MANAGER, manager.get()));
            check_hresult(attrs->SetUINT32(MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, TRUE));
        }
        check_hresult(MFCreateSinkWriterFromURL(file, nullptr, attrs.get(), writer.put()));
        auto out = mediaType(MFMediaType_Video, hdr ? MFVideoFormat_HEVC : MFVideoFormat_H264);
        format(out.get());
        const auto bps = std::clamp<uint64_t>(uint64_t(d.width) * d.height * d.fps / 4, 12000000, 300000000);
        check_hresult(out->SetUINT32(MF_MT_AVG_BITRATE, static_cast<UINT32>(bps)));
        if (nv) {
            check_hresult(out->SetBlob(MF_MT_MPEG_SEQUENCE_HEADER, nv->headers.data(), static_cast<UINT32>(nv->headers.size())));
            check_hresult(writer->AddStream(out.get(), &video));
            check_hresult(writer->SetInputMediaType(video, out.get(), nullptr));
        } else {
            auto in = mediaType(MFMediaType_Video, MFVideoFormat_NV12);
            format(in.get());
            check_hresult(out->SetUINT32(MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High));
            check_hresult(writer->AddStream(out.get(), &video));
            check_hresult(writer->SetInputMediaType(video, in.get(), nullptr));
        }
        if (sound) addAudio();
        check_hresult(writer->BeginWriting());
    }

    void frame(ID3D11Texture2D* image, Tick time) {
        if (nv) {
            if (nv->full()) drain(time);
            nv->submit(*converter, image, time);
        } else {
            drain(time);
            Surface dest;
            dest.create(d, false);
            converter->convert(image, dest);
            com_ptr<IMFMediaBuffer> dxgi;
            check_hresult(MFCreateDXGISurfaceBuffer(__uuidof(ID3D11Texture2D), dest.texture.get(), 0, FALSE, dxgi.put()));
            check_hresult(dxgi->SetCurrentLength(d.width * d.height * 3 / 2));
            check_hresult(MFCreateSample(pending.put()));
            check_hresult(pending->AddBuffer(dxgi.get()));
            check_hresult(pending->SetSampleTime(time));
            pendingTime = time;
        }
    }

    void samples(const short* data, DWORD count, Tick time, Tick duration) {
        write(audio, data, count * 4, time, duration, false);
    }

    void finish(Tick end) {
        if (nv) nv->finish();
        if (!nv) drain(end);
        while (nv && nv->pending()) drain(end);
        check_hresult(writer->Finalize());
    }
};
