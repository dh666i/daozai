#pragma once
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11_4.h>
#include <dxgi1_6.h>
#include <winrt/base.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdio>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

using winrt::com_ptr;
using winrt::check_hresult;
using Tick = long long; // Media Foundation, WGC and WASAPI use 100 ns units.
constexpr Tick second = 10000000;

inline Tick now() {
    LARGE_INTEGER ticks, frequency;
    QueryPerformanceCounter(&ticks);
    QueryPerformanceFrequency(&frequency);
    return static_cast<Tick>(static_cast<double>(ticks.QuadPart) * second / frequency.QuadPart);
}

struct Display {
    HMONITOR monitor{};
    UINT width{}, height{}, fps = 60;
    bool hdr = false;
    // Windows reports the user's SDR reference white in units of 1/1000 of 80 nits.
    float white = 2.5375f;
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> context;

    void readMode(const wchar_t* name) {
        UINT n = 0, m = 0;
        if (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &n, &m)) return;
        std::vector<DISPLAYCONFIG_PATH_INFO> paths(n);
        std::vector<DISPLAYCONFIG_MODE_INFO> modes(m);
        if (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &n, paths.data(), &m, modes.data(), nullptr)) return;
        for (UINT i = 0; i < n; ++i) {
            const auto& s = paths[i].sourceInfo;
            const auto& t = paths[i].targetInfo;
            DISPLAYCONFIG_SOURCE_DEVICE_NAME source{};
            source.header = {DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof(source), s.adapterId, s.id};
            if (DisplayConfigGetDeviceInfo(&source.header) || _wcsicmp(name, source.viewGdiDeviceName)) continue;
            if (t.refreshRate.Denominator && t.refreshRate.Numerator)
                fps = std::max(1L, std::lround(double(t.refreshRate.Numerator) / t.refreshRate.Denominator));
#ifdef NTDDI_WIN11_GA
            DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2 info{};
            info.header = {DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2, sizeof(info), t.adapterId, t.id};
            if (!DisplayConfigGetDeviceInfo(&info.header))
                hdr = info.activeColorMode == DISPLAYCONFIG_ADVANCED_COLOR_MODE_HDR;
#endif
            DISPLAYCONFIG_SDR_WHITE_LEVEL level{};
            level.header = {DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, sizeof(level), t.adapterId, t.id};
            if (!DisplayConfigGetDeviceInfo(&level.header) && level.SDRWhiteLevel >= 1000)
                white = level.SDRWhiteLevel / 1000.f;
            return;
        }
    }

    Display() {
        monitor = MonitorFromPoint({0, 0}, MONITOR_DEFAULTTOPRIMARY);
        com_ptr<IDXGIFactory1> factory;
        check_hresult(CreateDXGIFactory1(IID_PPV_ARGS(factory.put())));
        for (UINT i = 0;; ++i) {
            com_ptr<IDXGIAdapter1> adapter;
            if (FAILED(factory->EnumAdapters1(i, adapter.put()))) break;
            for (UINT j = 0;; ++j) {
                com_ptr<IDXGIOutput> output;
                if (FAILED(adapter->EnumOutputs(j, output.put()))) break;
                DXGI_OUTPUT_DESC desc{};
                if (FAILED(output->GetDesc(&desc)) || desc.Monitor != monitor) continue;
                auto rect = desc.DesktopCoordinates;
                width = (rect.right - rect.left) & ~1u;
                height = (rect.bottom - rect.top) & ~1u;
                DXGI_OUTPUT_DESC1 color{};
                if (auto output6 = output.try_as<IDXGIOutput6>())
                    hdr = SUCCEEDED(output6->GetDesc1(&color)) && color.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                DEVMODEW mode{};
                mode.dmSize = sizeof(mode);
                if (EnumDisplaySettingsW(desc.DeviceName, ENUM_CURRENT_SETTINGS, &mode) && mode.dmDisplayFrequency > 1)
                    fps = mode.dmDisplayFrequency;
                readMode(desc.DeviceName);
                check_hresult(D3D11CreateDevice(adapter.get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, nullptr, 0,
                    D3D11_SDK_VERSION, device.put(), nullptr, context.put()));
                context.as<ID3D11Multithread>()->SetMultithreadProtected(TRUE);
                return;
            }
        }
        throw std::runtime_error("找不到主显示器");
    }
};
