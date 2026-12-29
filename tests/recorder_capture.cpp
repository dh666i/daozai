#define DAOZAI_RECORDER_TEST
#include "../helpers/recorder/main.cpp"
#include <thread>
#include <future>
std::atomic_bool done{false};

// Dedicated, non-activating bottom window. Each frame has a binary counter
// and known scRGB levels. No desktop content is sampled.
void draw(std::promise<HWND>& promise) try {
    winrt::init_apartment();
    Display d;
    WNDCLASSW cls{};
    cls.lpfnWndProc = DefWindowProcW;
    cls.lpszClassName = L"DaozaiRecorderColorTest";
    cls.hInstance = GetModuleHandle(nullptr);
    RegisterClassW(&cls);
    auto hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, cls.lpszClassName, L"Recorder color test",
                                WS_POPUP, 0, 0, d.width, d.height, nullptr, nullptr, cls.hInstance, nullptr);
    winrt::check_pointer(hwnd);
    SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, d.width, d.height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    auto ctx = d.context.as<ID3D11DeviceContext1>();
    auto adapter = d.device.as<IDXGIDevice>();
    com_ptr<IDXGIAdapter> parent;
    check_hresult(adapter->GetAdapter(parent.put()));
    com_ptr<IDXGIFactory2> factory;
    check_hresult(parent->GetParent(IID_PPV_ARGS(factory.put())));
    DXGI_SWAP_CHAIN_DESC1 desc{};
    desc.Width = d.width;
    desc.Height = d.height;
    desc.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = 3;
    desc.SampleDesc.Count = 1;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    com_ptr<IDXGISwapChain1> chain;
    check_hresult(factory->CreateSwapChainForHwnd(d.device.get(), hwnd, &desc, nullptr, nullptr, chain.put()));
    check_hresult(chain.as<IDXGISwapChain3>()->SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709));
    com_ptr<ID3D11Texture2D> tex;
    check_hresult(chain->GetBuffer(0, IID_PPV_ARGS(tex.put())));
    com_ptr<ID3D11RenderTargetView> rtv;
    check_hresult(d.device->CreateRenderTargetView(tex.get(), nullptr, rtv.put()));
    int i = 0;
    Tick start = now();
    while (!done && now() - start < 60 * second) {
        MSG msg;
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        float gray[]{0.1f, 0.1f, 0.1f, 1};
        ctx->ClearRenderTargetView(rtv.get(), gray);
        constexpr float highlights[]{0, 0.1f, 0.5f, 1, 2, 3, 4, 6, 8, 10, 12.5, 25};
        constexpr float ramp[]{0, 0.015f, 0.03f, 0.06f, 0.125f, 0.20f, 0.30f, 0.4f, 0.5f, 0.65f, 0.8f, 1.0f};
        const auto& levels = d.hdr ? highlights : ramp;
        for (int j = 0; j < 12; j++) {
            float v = levels[j];
            float a[] = {v, v, v, 1};
            RECT r{j * 64 + 100, 100, j * 64 + 164, 164};
            ctx->ClearView(rtv.get(), a, &r, 1);
            if (i & (1 << j)) {
                RECT b{j * 64 + 100, 200, j * 64 + 164, 264};
                float high[]{2, 2, 2, 1};
                ctx->ClearView(rtv.get(), high, &b, 1);
            }
        }
        check_hresult(chain->Present(1, 0));
        if (i++ == 20)
            promise.set_value(hwnd);
    }
    DestroyWindow(hwnd);
} catch (...) {
    try {
        promise.set_exception(std::current_exception());
    } catch (const std::future_error&) {
    }
}
int wmain(int argc, wchar_t** argv) try {
    setvbuf(stdout, nullptr, _IONBF, 0);
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    winrt::init_apartment();
    check_hresult(MFStartup(MF_VERSION));
    Options opt(argc, argv);
    Display d;
    if (d.width < 880 || d.height < 280)
        throw std::runtime_error("Test requires a display of at least 880 x 280.");
    if (!d.hdr && !opt.sdr)
        throw std::runtime_error("HDR unavailable. Use -SdrOnly to test native SDR recording.");
    if (opt.system || opt.mic)
        throw std::runtime_error("Only silent tests are supported.");
    Audio audio(false, false);
    auto movie = openMovie(d, opt, opt.output);
    if (!movie->hdr && !opt.sdr)
        throw std::runtime_error("Test requires HEVC Main 10 NVENC.");
    std::promise<HWND> p;
    auto f = p.get_future();
    std::thread t(draw, std::ref(p));
    try {
        auto hwnd = f.get();
        capture(d, *movie, audio, hwnd);
    } catch (...) {
        done = true;
        t.join();
        throw;
    }
    done = true;
    t.join();
    puts("DONE");
    return 0;
} catch (const winrt::hresult_error& e) {
    fprintf(stderr, "Windows error 0x%08X %s\n", static_cast<unsigned>(e.code()),
            winrt::to_string(e.message()).c_str());
    return 1;
} catch (const std::exception& e) {
    fprintf(stderr, "%s\n", e.what());
    return 1;
}
