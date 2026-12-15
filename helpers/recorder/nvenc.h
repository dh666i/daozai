#pragma once
#include "color.h"
#include <nvEncodeAPI.h>

// Use the installed display driver's encoder. No CUDA toolkit or runtime download.
class NvEncoder {
    struct Slot {
        Surface surface;
        NV_ENC_REGISTERED_PTR registered{};
        NV_ENC_INPUT_PTR mapped{};
        NV_ENC_OUTPUT_PTR output{};
        Tick time{};
    };
    const Display& d;
    HMODULE dll = nullptr;
    NV_ENCODE_API_FUNCTION_LIST api{};
    void* encoder = nullptr;
    NV_ENC_BUFFER_FORMAT format{};
    std::array<Slot, 5> slots{};
    size_t sent = 0, received = 0;

    static void check(NVENCSTATUS status) {
        if (status != NV_ENC_SUCCESS)
            throw std::runtime_error("NVENC error " + std::to_string(status));
    }

public:
    std::vector<BYTE> headers;
    explicit NvEncoder(const Display& display) : d(display) {}
    NvEncoder(const NvEncoder&) = delete;

    void open(bool hdr) {
        dll = LoadLibraryExW(L"nvEncodeAPI64.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!dll) throw std::runtime_error("NVENC unavailable");
        auto create = reinterpret_cast<decltype(&NvEncodeAPICreateInstance)>(
            GetProcAddress(dll, "NvEncodeAPICreateInstance"));
        if (!create) throw std::runtime_error("No NVENC interface");
        api.version = NV_ENCODE_API_FUNCTION_LIST_VER;
        check(create(&api));
        NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS session{NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER};
        session.deviceType = NV_ENC_DEVICE_TYPE_DIRECTX;
        session.device = d.device.get();
        session.apiVersion = NVENCAPI_VERSION;
        check(api.nvEncOpenEncodeSessionEx(&session, &encoder));

        format = hdr ? NV_ENC_BUFFER_FORMAT_YUV420_10BIT : NV_ENC_BUFFER_FORMAT_NV12;
        NV_ENC_INITIALIZE_PARAMS params{NV_ENC_INITIALIZE_PARAMS_VER};
        params.encodeGUID = hdr ? NV_ENC_CODEC_HEVC_GUID : NV_ENC_CODEC_H264_GUID;
        const auto rate = uint64_t(d.width) * d.height * d.fps;
        // At 4K high refresh, leave room for real-time capture. Keep quantization
        // low on all presets so motion increases file size instead of losing detail.
        params.presetGUID = rate > 1600000000 ? NV_ENC_PRESET_P1_GUID :
            (rate > 600000000 ? NV_ENC_PRESET_P3_GUID : NV_ENC_PRESET_P5_GUID);
        params.tuningInfo = NV_ENC_TUNING_INFO_HIGH_QUALITY;
        params.darWidth = params.encodeWidth = d.width;
        params.darHeight = params.encodeHeight = d.height;
        params.frameRateNum = d.fps;
        params.frameRateDen = 1;
        params.enablePTD = 1;
        NV_ENC_PRESET_CONFIG preset{NV_ENC_PRESET_CONFIG_VER};
        preset.presetCfg.version = NV_ENC_CONFIG_VER;
        check(api.nvEncGetEncodePresetConfigEx(encoder, params.encodeGUID, params.presetGUID,
                                               params.tuningInfo, &preset));
        auto& cfg = preset.presetCfg;
        params.encodeConfig = &cfg;
        cfg.frameIntervalP = 1;
        cfg.gopLength = d.fps * 2;
        cfg.rcParams = {};
        cfg.rcParams.version = NV_ENC_RC_PARAMS_VER;
        cfg.rcParams.rateControlMode = NV_ENC_PARAMS_RC_CONSTQP;
        cfg.rcParams.constQP = {12, 12, 10};
        cfg.profileGUID = hdr ? NV_ENC_HEVC_PROFILE_MAIN10_GUID : NV_ENC_H264_PROFILE_HIGH_GUID;
        auto& hevc = cfg.encodeCodecConfig.hevcConfig;
        auto& avc = cfg.encodeCodecConfig.h264Config;
        if (hdr) {
            hevc.chromaFormatIDC = 1;
            hevc.inputBitDepth = hevc.outputBitDepth = NV_ENC_BIT_DEPTH_10;
            hevc.idrPeriod = cfg.gopLength;
            hevc.repeatSPSPPS = 1;
        } else {
            avc.chromaFormatIDC = 1;
            avc.idrPeriod = cfg.gopLength;
            avc.repeatSPSPPS = 1;
        }
        auto& vui = hdr ? hevc.hevcVUIParameters : avc.h264VUIParameters;
        vui.videoSignalTypePresentFlag = vui.colourDescriptionPresentFlag = 1;
        vui.videoFormat = NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
        vui.videoFullRangeFlag = 0;
        vui.colourPrimaries = hdr ? NV_ENC_VUI_COLOR_PRIMARIES_BT2020 : NV_ENC_VUI_COLOR_PRIMARIES_BT709;
        vui.transferCharacteristics = hdr ? NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SMPTE2084 : NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
        vui.colourMatrix = hdr ? NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL : NV_ENC_VUI_MATRIX_COEFFS_BT709;
        check(api.nvEncInitializeEncoder(encoder, &params));

        headers.resize(4096);
        uint32_t bytes = 0;
        NV_ENC_SEQUENCE_PARAM_PAYLOAD sequence{NV_ENC_SEQUENCE_PARAM_PAYLOAD_VER};
        sequence.spsppsBuffer = headers.data();
        sequence.inBufferSize = static_cast<uint32_t>(headers.size());
        sequence.outSPSPPSPayloadSize = &bytes;
        check(api.nvEncGetSequenceParams(encoder, &sequence));
        headers.resize(bytes);

        for (auto& slot : slots) {
            slot.surface.create(d, hdr);
            NV_ENC_REGISTER_RESOURCE resource{NV_ENC_REGISTER_RESOURCE_VER};
            resource.resourceType = NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
            resource.resourceToRegister = slot.surface.texture.get();
            resource.width = d.width;
            resource.height = d.height;
            resource.bufferFormat = format;
            check(api.nvEncRegisterResource(encoder, &resource));
            slot.registered = resource.registeredResource;
            NV_ENC_CREATE_BITSTREAM_BUFFER buffer{NV_ENC_CREATE_BITSTREAM_BUFFER_VER};
            check(api.nvEncCreateBitstreamBuffer(encoder, &buffer));
            slot.output = buffer.bitstreamBuffer;
        }
    }

    bool full() const { return sent - received == slots.size(); }
    bool pending() const { return sent != received; }

    void submit(Converter& converter, ID3D11Texture2D* frame, Tick time) {
        auto& slot = slots[sent % slots.size()];
        converter.convert(frame, slot.surface);
        NV_ENC_MAP_INPUT_RESOURCE map{NV_ENC_MAP_INPUT_RESOURCE_VER};
        map.registeredResource = slot.registered;
        check(api.nvEncMapInputResource(encoder, &map));
        slot.mapped = map.mappedResource;
        slot.time = time;
        NV_ENC_PIC_PARAMS pic{NV_ENC_PIC_PARAMS_VER};
        pic.inputWidth = d.width;
        pic.inputHeight = d.height;
        pic.inputTimeStamp = time;
        pic.inputBuffer = slot.mapped;
        pic.bufferFmt = format;
        pic.outputBitstream = slot.output;
        pic.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
        check(api.nvEncEncodePicture(encoder, &pic));
        ++sent;
    }

    template<class F> void receive(Tick end, F write) {
        auto& slot = slots[received % slots.size()];
        Tick next = received + 1 < sent ? slots[(received + 1) % slots.size()].time : end;
        NV_ENC_LOCK_BITSTREAM bitstream{NV_ENC_LOCK_BITSTREAM_VER};
        bitstream.outputBitstream = slot.output;
        check(api.nvEncLockBitstream(encoder, &bitstream));
        try {
            write(bitstream.bitstreamBufferPtr, bitstream.bitstreamSizeInBytes,
                  slot.time, std::max<Tick>(1, next - slot.time), bitstream.pictureType == NV_ENC_PIC_TYPE_IDR);
        } catch (...) {
            api.nvEncUnlockBitstream(encoder, slot.output);
            throw;
        }
        check(api.nvEncUnlockBitstream(encoder, slot.output));
        check(api.nvEncUnmapInputResource(encoder, slot.mapped));
        slot.mapped = nullptr;
        ++received;
    }

    void finish() {
        NV_ENC_PIC_PARAMS eos{NV_ENC_PIC_PARAMS_VER};
        eos.encodePicFlags = NV_ENC_PIC_FLAG_EOS;
        check(api.nvEncEncodePicture(encoder, &eos));
    }

    ~NvEncoder() {
        if (encoder) {
            for (auto& slot : slots) {
                if (slot.mapped) api.nvEncUnmapInputResource(encoder, slot.mapped);
                if (slot.registered) api.nvEncUnregisterResource(encoder, slot.registered);
                if (slot.output) api.nvEncDestroyBitstreamBuffer(encoder, slot.output);
            }
            api.nvEncDestroyEncoder(encoder);
        }
        if (dll) FreeLibrary(dll);
    }
};
