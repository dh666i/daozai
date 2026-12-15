// Each thread converts one 2x2 pixel group, including the 4:2:0 chroma average.
// Windows Graphics Capture supplies linear scRGB (80 nits = 1) on HDR displays.
Texture2D<float4> screen : register(t0);
RWTexture2D<unorm float> luma : register(u0);
RWTexture2D<unorm float2> chroma : register(u1);
cbuffer Mode : register(b0) {
    uint2 size;
    float paperWhite;
    uint mode; // 0 = sRGB desktop, 1 = scRGB -> SDR, 2 = scRGB -> HDR
};

float3 pq(float3 rgb) {
    float3 n = pow(saturate(rgb * (80.0 / 10000.0)), 2610.0 / 16384.0);
    return pow((3424.0 / 4096.0 + (2413.0 / 128.0) * n) /
               (1.0 + (2392.0 / 128.0) * n), 2523.0 / 32.0);
}

float3 transfer(float3 rgb) {
    if (mode == 0) return rgb;
    if (mode == 2) {
        // Transform before clamping. Wide-gamut colors can have negative scRGB components.
        const float3x3 to2020 = float3x3(
            0.627404, 0.329283, 0.043313,
            0.069097, 0.919540, 0.011363,
            0.016391, 0.088013, 0.895596);
        return pq(mul(to2020, rgb));
    }
    // Match the Windows SDR white slider. Compress only the shoulder and preserve hue.
    rgb = max(0, rgb / paperWhite);
    float peak = max(rgb.r, max(rgb.g, rgb.b));
    float shoulder = max(0, peak - 0.75);
    if (peak > 0.75) rgb *= (0.75 + 0.25 * shoulder / (shoulder + 0.25)) / peak;
    return rgb <= 0.0031308 ? 12.92 * rgb : 1.055 * pow(abs(rgb), 1.0 / 2.4) - 0.055;
}

[numthreads(8, 8, 1)]
void convert(uint3 tid : SV_DispatchThreadID) {
    uint2 p = tid.xy * 2;
    if (any(p >= size)) return;
    const float3 weights = mode == 2 ? float3(0.2627, 0.6780, 0.0593) : float3(0.2126, 0.7152, 0.0722);
    // P010 stores 10-bit values left aligned in 16 bits. NV12 stores 8-bit values.
    const float scale = mode == 2 ? 256.0 / 65535.0 : 1.0 / 255.0;
    float2 uv = 0;
    [unroll] for (uint i = 0; i < 4; i++) {
        uint2 xy = p + uint2(i & 1, i >> 1);
        float3 rgb = transfer(screen[xy].rgb);
        float y = dot(rgb, weights);
        luma[xy] = (16.0 + 219.0 * y) * scale;
        uv += (rgb.br - y) / (2.0 * (1.0 - weights.br));
    }
    chroma[tid.xy] = (128.0 + 56.0 * uv) * scale;
}
