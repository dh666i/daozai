#pragma once
#include "movie.h"
#include <mmdeviceapi.h>
#include <audioclient.h>

// Both endpoints use the same QPC timeline as the video. Mix only a short bounded
// window. Silent loopback endpoints can go indefinitely without a single packet.
class AudioSource {
    com_ptr<IAudioClient> client;
    com_ptr<IAudioCaptureClient> capture;
    std::array<short, 48000 * 2> ring{};
    Tick epoch = 0, offset = 0;
    int64_t next = -1;
public:
    void open(bool microphone) {
        auto devices = winrt::create_instance<IMMDeviceEnumerator>(__uuidof(MMDeviceEnumerator));
        com_ptr<IMMDevice> device;
        check_hresult(devices->GetDefaultAudioEndpoint(microphone ? eCapture : eRender, eConsole, device.put()));
        check_hresult(device->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, client.put_void()));
        WAVEFORMATEX format{WAVE_FORMAT_PCM, 2, 48000, 192000, 4, 16, 0};
        auto flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if (!microphone) flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        check_hresult(client->Initialize(AUDCLNT_SHAREMODE_SHARED, flags, second / 4, 0, &format, nullptr));
        check_hresult(client->GetService(IID_PPV_ARGS(capture.put())));
    }

    void start(Tick start, Tick elapsed) {
        epoch = start;
        offset = elapsed;
        next = -1;
        check_hresult(client->Start());
    }

    void stop() {
        check_hresult(client->Stop());
        check_hresult(client->Reset());
    }

    void read(int64_t written) {
        for (;;) {
            UINT32 n;
            DWORD flags;
            BYTE* data;
            UINT64 stamp;
            HRESULT hr = capture->GetBuffer(&data, &n, &flags, nullptr, &stamp);
            if (hr == AUDCLNT_S_BUFFER_EMPTY) break;
            check_hresult(hr);
            Tick position = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR ?
                now() - Tick(n) * second / 48000 : Tick(stamp);
            int64_t first = (position - epoch + offset) * 48000 / second;
            // Smooth packet timestamp jitter, resync on gaps or drift over 3 ms.
            if (next >= 0 && std::abs(first - next) < 144) first = next;
            next = first + n;
            if (!(flags & AUDCLNT_BUFFERFLAGS_SILENT)) {
                auto pcm = reinterpret_cast<const short*>(data);
                for (UINT32 i = 0; i < n; ++i) {
                    int64_t pos = first + i;
                    if (pos < written || pos >= written + 48000) continue;
                    size_t idx = (pos % 48000) * 2;
                    ring[idx] = pcm[i * 2];
                    ring[idx + 1] = pcm[i * 2 + 1];
                }
            }
            check_hresult(capture->ReleaseBuffer(n));
        }
    }

    int pop(size_t pos) {
        auto s = ring[pos];
        ring[pos] = 0;
        return s;
    }
    void clear() { ring.fill(0); }
};

class Audio {
    std::vector<std::unique_ptr<AudioSource>> sources;
    int64_t written = 0;
public:
    Audio(bool system, bool mic) {
        for (bool input : {false, true}) {
            if (input ? mic : system) {
                auto src = std::make_unique<AudioSource>();
                src->open(input);
                sources.push_back(std::move(src));
            }
        }
    }

    void start(Tick epoch, Tick elapsed) {
        for (auto& src : sources) src->start(epoch, elapsed);
    }

    void pump(Movie& movie, Tick elapsed, bool finish) {
        if (sources.empty()) return;
        for (auto& src : sources) src->read(written);
        // Allow 50 ms for WASAPI delivery. Flush exactly to the cut on pause/stop.
        int64_t target = (elapsed - (finish ? 0 : second / 20)) * 48000 / second;
        while (target - written >= (finish ? 1 : 480)) {
            DWORD n = static_cast<DWORD>(std::min<int64_t>(480, target - written));
            short block[960];
            for (DWORD i = 0; i < n * 2; ++i) {
                int value = 0;
                for (auto& src : sources) value += src->pop((written * 2 + i) % 96000);
                block[i] = static_cast<short>(std::clamp(value, -32768, 32767));
            }
            Tick begin = written * second / 48000;
            written += n;
            movie.samples(block, n, begin, written * second / 48000 - begin);
        }
        if (finish) {
            for (auto& src : sources) {
                src->stop();
                src->clear();
            }
        }
    }
};
