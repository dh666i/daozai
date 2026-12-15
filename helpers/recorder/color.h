#pragma once
#include "display.h"
#include "color_shader.h"

struct Surface {
    com_ptr<ID3D11Texture2D> texture;
    com_ptr<ID3D11UnorderedAccessView> y, uv;

    void create(const Display& d, bool hdr) {
        D3D11_TEXTURE2D_DESC desc{d.width, d.height, 1, 1, hdr ? DXGI_FORMAT_P010 : DXGI_FORMAT_NV12,
            {1, 0}, D3D11_USAGE_DEFAULT, D3D11_BIND_UNORDERED_ACCESS};
        check_hresult(d.device->CreateTexture2D(&desc, nullptr, texture.put()));
        D3D11_UNORDERED_ACCESS_VIEW_DESC view{};
        view.ViewDimension = D3D11_UAV_DIMENSION_TEXTURE2D;
        view.Format = hdr ? DXGI_FORMAT_R16_UNORM : DXGI_FORMAT_R8_UNORM;
        check_hresult(d.device->CreateUnorderedAccessView(texture.get(), &view, y.put()));
        view.Format = hdr ? DXGI_FORMAT_R16G16_UNORM : DXGI_FORMAT_R8G8_UNORM;
        check_hresult(d.device->CreateUnorderedAccessView(texture.get(), &view, uv.put()));
    }
};

class Converter {
    const Display& d;
    com_ptr<ID3D11ComputeShader> shader;
    com_ptr<ID3D11Buffer> mode;
    com_ptr<ID3D11Texture2D> copy;
    com_ptr<ID3D11ShaderResourceView> copyView;
public:
    Converter(const Display& display, bool hdr) : d(display) {
        check_hresult(d.device->CreateComputeShader(colorShader, sizeof(colorShader), nullptr, shader.put()));
        struct { UINT width, height; float white; UINT format; } params{d.width, d.height, d.white, hdr ? 2u : UINT(d.hdr)};
        D3D11_BUFFER_DESC desc{sizeof(params), D3D11_USAGE_IMMUTABLE, D3D11_BIND_CONSTANT_BUFFER};
        D3D11_SUBRESOURCE_DATA data{&params};
        check_hresult(d.device->CreateBuffer(&desc, &data, mode.put()));
    }

    void convert(ID3D11Texture2D* input, const Surface& dest) {
        D3D11_TEXTURE2D_DESC desc;
        input->GetDesc(&desc);
        com_ptr<ID3D11ShaderResourceView> view;
        if (desc.BindFlags & D3D11_BIND_SHADER_RESOURCE) {
            check_hresult(d.device->CreateShaderResourceView(input, nullptr, view.put()));
        } else {
            if (!copy) {
                desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
                desc.MiscFlags = 0;
                check_hresult(d.device->CreateTexture2D(&desc, nullptr, copy.put()));
                check_hresult(d.device->CreateShaderResourceView(copy.get(), nullptr, copyView.put()));
            }
            d.context->CopyResource(copy.get(), input);
            view = copyView;
        }
        ID3D11UnorderedAccessView* targets[]{dest.y.get(), dest.uv.get()};
        auto* constants = mode.get();
        auto* source = view.get();
        d.context->CSSetShader(shader.get(), nullptr, 0);
        d.context->CSSetConstantBuffers(0, 1, &constants);
        d.context->CSSetShaderResources(0, 1, &source);
        d.context->CSSetUnorderedAccessViews(0, 2, targets, nullptr);
        d.context->Dispatch((d.width + 15) / 16, (d.height + 15) / 16, 1);
        source = nullptr;
        targets[0] = targets[1] = nullptr;
        d.context->CSSetShaderResources(0, 1, &source);
        d.context->CSSetUnorderedAccessViews(0, 2, targets, nullptr);
    }
};
