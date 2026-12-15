#pragma once
#include "display.h"
#include <atomic>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>

namespace wgc = winrt::Windows::Graphics::Capture;
namespace dx = winrt::Windows::Graphics::DirectX;

class Capture {
    std::shared_ptr<winrt::handle> event;
    wgc::Direct3D11CaptureFramePool pool{nullptr};
    wgc::GraphicsCaptureSession session{nullptr};
    wgc::GraphicsCaptureItem item{nullptr};
    wgc::Direct3D11CaptureFramePool::FrameArrived_revoker arrived;
    wgc::GraphicsCaptureItem::Closed_revoker closed;
    std::shared_ptr<std::atomic_bool> ended = std::make_shared<std::atomic_bool>(false);
public:
    explicit Capture(const Display& d, HWND testWindow = nullptr) {
        event = std::make_shared<winrt::handle>(winrt::check_pointer(CreateEventW(nullptr, FALSE, FALSE, nullptr)));
        auto factory = winrt::get_activation_factory<wgc::GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
        if (testWindow)
            check_hresult(factory->CreateForWindow(testWindow, winrt::guid_of<wgc::IGraphicsCaptureItem>(), winrt::put_abi(item)));
        else
            check_hresult(factory->CreateForMonitor(d.monitor, winrt::guid_of<wgc::IGraphicsCaptureItem>(), winrt::put_abi(item)));
        closed = item.Closed(winrt::auto_revoke, [done = ended](auto&&, auto&&) { *done = true; });
        com_ptr<::IInspectable> device;
        check_hresult(CreateDirect3D11DeviceFromDXGIDevice(d.device.as<IDXGIDevice>().get(), device.put()));
        pool = wgc::Direct3D11CaptureFramePool::CreateFreeThreaded(device.as<dx::Direct3D11::IDirect3DDevice>(),
            d.hdr ? dx::DirectXPixelFormat::R16G16B16A16Float : dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,
            4, item.Size());
        arrived = pool.FrameArrived(winrt::auto_revoke, [signal = event](auto&&, auto&&) { SetEvent(signal->get()); });
        session = pool.CreateCaptureSession(item);
#ifdef NTDDI_WIN11_GE
        if (auto settings = session.try_as<wgc::IGraphicsCaptureSession5>()) {
            // Request each compositor update on Windows 11 24H2 and later.
            try { settings.MinUpdateInterval(winrt::Windows::Foundation::TimeSpan{0}); }
            catch (const winrt::hresult_error&) { }
        }
#endif
        session.StartCapture();
    }

    ~Capture() {
        arrived.revoke();
        closed.revoke();
        try { session.Close(); pool.Close(); } catch (...) {}
    }

    wgc::Direct3D11CaptureFrame next(DWORD timeout) {
        if (*ended) throw std::runtime_error("捕获已关闭");
        if (auto frame = pool.TryGetNextFrame()) return frame;
        WaitForSingleObject(event->get(), timeout);
        return pool.TryGetNextFrame();
    }

    static com_ptr<ID3D11Texture2D> texture(const wgc::Direct3D11CaptureFrame& frame, const Display& d) {
        auto size = frame.ContentSize();
        if ((size.Width & ~1u) != d.width || (size.Height & ~1u) != d.height)
            throw std::runtime_error("显示器分辨率已变更");
        auto access = frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        com_ptr<ID3D11Texture2D> tex;
        check_hresult(access->GetInterface(IID_PPV_ARGS(tex.put())));
        return tex;
    }
};
