#include "audio.h"
#include "capture.h"
#include <filesystem>

namespace fs = std::filesystem;

struct Options {
    fs::path output;
    bool sdr = false, system = false, mic = false;
    Options(int argc, wchar_t** argv) {
        for (int i = 1; i < argc; ++i) {
            std::wstring arg = argv[i];
            if (arg == L"--output" && output.empty() && i + 1 < argc) output = fs::absolute(argv[++i]);
            else if (arg == L"--system-audio") system = true;
            else if (arg == L"--microphone") mic = true;
            else if (arg == L"--sdr") sdr = true;
            else throw std::runtime_error("录制参数无效");
        }
        if (_wcsicmp(output.extension().c_str(), L".mp4") || fs::exists(output))
            throw std::runtime_error("请指定新的 MP4 文件");
    }
};

// Parent controls arrive via a redirected pipe. Never block shutdown on a console reader.
class Controls {
    HANDLE pipe = GetStdHandle(STD_INPUT_HANDLE);
    std::string input;
public:
    std::string read() {
        DWORD available;
        if (!PeekNamedPipe(pipe, nullptr, 0, nullptr, &available, nullptr)) return "stop";
        if (available) {
            char buf[128];
            DWORD bytes;
            if (!ReadFile(pipe, buf, std::min<DWORD>(available, sizeof(buf)), &bytes, nullptr)) return "stop";
            input.append(buf, bytes);
        }
        auto end = input.find('\n');
        if (end == std::string::npos) return input.size() > 128 ? "stop" : "";
        auto command = input.substr(0, end);
        input.erase(0, end + 1);
        if (!command.empty() && command.back() == '\r') command.pop_back();
        return command;
    }
};

static std::unique_ptr<Movie> openMovie(Display& d, const Options& options, const fs::path& file) {
    auto create = [&](bool hdr, bool nv) {
        auto movie = std::make_unique<Movie>(d);
        movie->open(file.c_str(), hdr, options.system || options.mic, nv);
        return movie;
    };
    for (bool hdr : {true, false}) {
        if (hdr && (options.sdr || !d.hdr)) continue;
        try { return create(hdr, true); }
        catch (const winrt::hresult_error&) {}
        catch (const std::runtime_error&) {}
    }
    // Older drivers may reject high frame rates at the native resolution.
    for (UINT lower : {144u, 120u, 90u, 60u, 30u}) {
        if (lower >= d.fps) continue;
        try { return create(false, false); }
        catch (const winrt::hresult_error&) { d.fps = lower; }
    }
    return create(false, false);
}

static void capture(Display& d, Movie& movie, Audio& audio, HWND testWindow = nullptr) {
    Controls input;
    auto screen = std::make_unique<Capture>(d, testWindow);
    Tick deadline = now() + 10 * second;
    Tick epoch = 0, elapsed = 0, last = -1, due = 0;
    unsigned long long count = 0;
    bool paused = false;
    for (;;) {
        if (epoch) {
            auto command = input.read();
            if (command == "stop" || (command == "pause" && !paused)) {
                if (!paused) {
                    elapsed += now() - epoch;
                    audio.pump(movie, elapsed, true);
                    screen.reset();
                }
                if (command == "stop") break;
                paused = true;
                puts("PAUSED");
            }
            if (paused) {
                if (command != "resume") { Sleep(10); continue; }
                screen = std::make_unique<Capture>(d, testWindow);
                epoch = 0;
                deadline = now() + 10 * second;
                paused = false;
            }
        }
        auto frame = screen->next(8);
        if (!epoch) {
            if (!frame) {
                if (now() > deadline) throw std::runtime_error("未收到屏幕画面");
                continue;
            }
            epoch = now();
            due = 0;
            audio.start(epoch, elapsed);
        }
        if (frame) {
            const Tick clock = now() - epoch;
            const Tick stamp = due == 0 ? 0 : std::clamp<Tick>(frame.SystemRelativeTime().count() - epoch, 0, clock);
            const Tick interval = second / d.fps;
            if (stamp + interval / 2 >= due && elapsed + stamp > last) {
                // Timestamp actual compositor updates. A static screen extends the previous
                // sample rather than generating a stream of duplicate pictures.
                auto texture = Capture::texture(frame, d);
                movie.frame(texture.get(), elapsed + stamp);
                last = elapsed + stamp;
                ++count;
                if (due == 0) {
                    if (count == 1) {
                        printf("MODE %u %u %u %s %s\n", d.width, d.height, d.fps,
                            movie.hdr ? "HDR" : (d.hdr ? "MAPPED" : "SDR"), movie.native() ? "NVENC" : "MF");
                        puts("READY");
                    } else puts("RESUMED");
                }
                due = std::max(due + interval, stamp + interval / 2);
            }
        }
        audio.pump(movie, elapsed + now() - epoch, false);
    }
    movie.finish(std::max(elapsed, last + 1));
    printf("STATS %llu %lld\n", count, elapsed);
}

static void run(const Options& options) {
    Display display;
    Audio audio(options.system, options.mic);
    fs::create_directories(options.output.parent_path());
    GUID id;
    check_hresult(CoCreateGuid(&id));
    wchar_t name[40];
    StringFromGUID2(id, name, 40);
    auto partial = options.output.parent_path() / (std::wstring(L".daozai-") + name + L".mp4");
    try {
        auto movie = openMovie(display, options, partial);
        capture(display, *movie, audio);
        movie.reset();
        if (!fs::file_size(partial)) throw std::runtime_error("录制文件为空");
    } catch (...) {
        DeleteFileW(partial.c_str());
        throw;
    }
    if (!MoveFileW(partial.c_str(), options.output.c_str()))
        throw std::runtime_error("无法保存，录制文件保留在原目录 " + winrt::to_string(partial.filename().wstring()));
    puts("DONE");
}

#ifndef DAOZAI_RECORDER_TEST
int wmain(int argc, wchar_t** argv) try {
    setvbuf(stdout, nullptr, _IONBF, 0);
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    winrt::init_apartment();
    check_hresult(MFStartup(MF_VERSION));
    run(Options(argc, argv));
    MFShutdown();
    return 0;
} catch (const winrt::hresult_error& e) {
    fprintf(stderr, "Windows 录制错误 0x%08X %s\n", static_cast<unsigned>(e.code()), winrt::to_string(e.message()).c_str());
    return 1;
} catch (const std::exception& e) {
    fprintf(stderr, "%s\n", e.what());
    return 1;
}
#endif
