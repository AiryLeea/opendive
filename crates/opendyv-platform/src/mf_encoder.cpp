// Windows hardware MFT, owned and used on the capture thread only.
// No software MFTs: the Rust caller already has a baseline OpenH264 fallback.
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mftransform.h>
#include <mferror.h>
#include <strmif.h>
#include <codecapi.h>
#include <cstdint>
#include <cstring>
#include <new>

namespace {
template<class T> struct Com {
    T* p = nullptr;
    Com() = default;
    Com(const Com&) = delete;
    Com& operator=(const Com&) = delete;
    ~Com() { reset(); }
    void reset() { if (p) p->Release(); p = nullptr; }
    T* operator->() const { return p; }
};
#define TRY_MF(call) do { HRESULT status_ = (call); if (FAILED(status_)) return status_; } while (0)

struct Encoder {
    Com<IMFTransform> mft;
    Com<IMFMediaEventGenerator> events;
    Com<ICodecAPI> controls;
    IMFActivate* activation = nullptr;
    UINT32 width, height, fps;
    bool uninit = false, started = false;
    unsigned need = 0;
    LONGLONG timestamp = 0;
    Encoder(UINT32 w, UINT32 h, UINT32 f) : width(w), height(h), fps(f) {}
    void release() {
        if (mft.p) mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        events.reset(); controls.reset(); mft.reset();
        if (activation) {
            activation->ShutdownObject();
            activation->Release();
            activation = nullptr;
        }
        need = 0;
    }
    ~Encoder() {
        release();
        if (started) MFShutdown();
        if (uninit) CoUninitialize();
    }
    HRESULT format(IMFMediaType* type, REFGUID subtype) {
        TRY_MF(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
        TRY_MF(type->SetGUID(MF_MT_SUBTYPE, subtype));
        TRY_MF(MFSetAttributeSize(type, MF_MT_FRAME_SIZE, width, height));
        TRY_MF(MFSetAttributeRatio(type, MF_MT_FRAME_RATE, fps, 1));
        TRY_MF(MFSetAttributeRatio(type, MF_MT_PIXEL_ASPECT_RATIO, 1, 1));
        return type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
    }
    HRESULT open_one(IMFActivate* item, UINT32 bitrate) {
        TRY_MF(item->ActivateObject(IID_PPV_ARGS(&mft.p)));
        activation = item;
        item->AddRef();
        Com<IMFAttributes> attrs;
        TRY_MF(mft->GetAttributes(&attrs.p));
        if (MFGetAttributeUINT32(attrs.p, MF_TRANSFORM_ASYNC, FALSE)) {
            TRY_MF(attrs->SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK, TRUE));
            TRY_MF(mft->QueryInterface(IID_PPV_ARGS(&events.p)));
        }
        attrs->SetUINT32(CODECAPI_AVLowLatencyMode, TRUE);
        // MinGW's strmif.h lacks the ICodecAPI uuid annotation.
        constexpr IID codec = {0x901db4c7,0x31ce,0x41a2,{0x85,0xdc,0x8f,0xa0,0xbf,0x41,0xb8,0xda}};
        if (SUCCEEDED(mft->QueryInterface(codec, reinterpret_cast<void**>(&controls.p)))) {
            VARIANT v = {};
            v.vt = VT_BOOL; v.boolVal = VARIANT_TRUE;
            controls->SetValue(&CODECAPI_AVLowLatencyMode, &v);
        }
        Com<IMFMediaType> out, in;
        TRY_MF(MFCreateMediaType(&out.p));
        TRY_MF(format(out.p, MFVideoFormat_H264));
        TRY_MF(out->SetUINT32(MF_MT_AVG_BITRATE, bitrate));
        TRY_MF(out->SetUINT32(MF_MT_MPEG2_PROFILE, 66));
        TRY_MF(out->SetUINT32(MF_MT_MPEG2_LEVEL, 31));
        TRY_MF(mft->SetOutputType(0, out.p, 0));
        TRY_MF(MFCreateMediaType(&in.p));
        TRY_MF(format(in.p, MFVideoFormat_NV12));
        TRY_MF(in->SetUINT32(MF_MT_DEFAULT_STRIDE, width));
        TRY_MF(mft->SetInputType(0, in.p, 0));
        TRY_MF(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0));
        return mft->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
    }
    HRESULT open(UINT32 bitrate) {
        HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        if (FAILED(hr) && hr != RPC_E_CHANGED_MODE) return hr;
        uninit = SUCCEEDED(hr);
        TRY_MF(MFStartup(MF_VERSION));
        started = true;
        IMFActivate** list = nullptr;
        UINT32 n = 0;
        MFT_REGISTER_TYPE_INFO output = {MFMediaType_Video, MFVideoFormat_H264};
        TRY_MF(MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE, nullptr, &output, &list, &n));
        hr = MF_E_TOPO_CODEC_NOT_FOUND;
        for (UINT32 i = 0; i < n; ++i) {
            if (FAILED(hr)) {
                hr = open_one(list[i], bitrate);
                if (FAILED(hr)) release();
            }
            list[i]->Release();
        }
        CoTaskMemFree(list);
        return hr;
    }
    // Never feed the next frame to elicit delayed output: a privacy change
    // must not be followed by a picture retained from the previous epoch.
    HRESULT wait(bool output) {
        if (!events.p) return S_OK;
        const auto deadline = GetTickCount64() + 100;
        do {
            if (!output && need) { --need; return S_OK; }
            Com<IMFMediaEvent> ev;
            HRESULT hr = events->GetEvent(MF_EVENT_FLAG_NO_WAIT, &ev.p);
            if (hr == MF_E_NO_EVENTS_AVAILABLE) { Sleep(1); continue; }
            TRY_MF(hr);
            MediaEventType type;
            TRY_MF(ev->GetType(&type));
            HRESULT status;
            TRY_MF(ev->GetStatus(&status));
            TRY_MF(status);
            if (type == METransformNeedInput) ++need;
            if (type == METransformHaveOutput) return output ? S_OK : E_UNEXPECTED;
            if (type == MEError) return E_FAIL;
        } while (GetTickCount64() < deadline);
        return HRESULT_FROM_WIN32(ERROR_TIMEOUT);
    }
    HRESULT encode(const BYTE* nv12, bool key, BYTE* dst, DWORD capacity, DWORD* size) {
        TRY_MF(wait(false));
        if (key && controls.p) {
            VARIANT v = {};
            v.vt = VT_UI4; v.ulVal = 1;
            controls->SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &v);
        }
        Com<IMFSample> input;
        Com<IMFMediaBuffer> raw;
        const DWORD bytes = width * height * 3 / 2;
        TRY_MF(MFCreateSample(&input.p));
        TRY_MF(MFCreateMemoryBuffer(bytes, &raw.p));
        BYTE* ptr = nullptr;
        TRY_MF(raw->Lock(&ptr, nullptr, nullptr));
        std::memcpy(ptr, nv12, bytes);
        TRY_MF(raw->Unlock());
        TRY_MF(raw->SetCurrentLength(bytes));
        TRY_MF(input->AddBuffer(raw.p));
        TRY_MF(input->SetSampleTime(timestamp));
        TRY_MF(input->SetSampleDuration(10000000 / fps));
        TRY_MF(mft->ProcessInput(0, input.p, 0));
        TRY_MF(wait(true));
        MFT_OUTPUT_STREAM_INFO info = {};
        TRY_MF(mft->GetOutputStreamInfo(0, &info));
        Com<IMFSample> sample;
        if (!(info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))) {
            Com<IMFMediaBuffer> buffer;
            if (!info.cbSize || info.cbSize > 32 * 1024 * 1024) return E_FAIL;
            TRY_MF(MFCreateSample(&sample.p));
            TRY_MF(MFCreateMemoryBuffer(info.cbSize, &buffer.p));
            TRY_MF(sample->AddBuffer(buffer.p));
        }
        MFT_OUTPUT_DATA_BUFFER data = {};
        data.pSample = sample.p;
        DWORD status = 0;
        HRESULT hr = mft->ProcessOutput(0, 1, &data, &status);
        if (data.pEvents) data.pEvents->Release();
        if (!sample.p) sample.p = data.pSample;
        TRY_MF(hr);
        if (!sample.p || data.dwStatus != 0) return E_FAIL;
        LONGLONG stamp;
        TRY_MF(sample->GetSampleTime(&stamp));
        if (timestamp != stamp) return E_FAIL;
        timestamp += 10000000 / fps;
        Com<IMFMediaBuffer> encoded;
        TRY_MF(sample->ConvertToContiguousBuffer(&encoded.p));
        DWORD len;
        TRY_MF(encoded->Lock(&ptr, nullptr, &len));
        if (len && len <= capacity) std::memcpy(dst, ptr, len);
        TRY_MF(encoded->Unlock());
        if (!len || len > capacity) return E_FAIL;
        *size = len;
        return S_OK;
    }
};
}

extern "C" HRESULT od_mf_open(UINT32 w, UINT32 h, UINT32 fps, UINT32 bitrate, void** handle) {
    *handle = nullptr;
    if (!w || !h || w > 4096 || h > 4096 || (w | h) & 1 || !fps || fps > 120) return E_INVALIDARG;
    Encoder* encoder = new(std::nothrow) Encoder(w,h,fps);
    if (!encoder) return E_OUTOFMEMORY;
    HRESULT hr = encoder->open(bitrate);
    if (FAILED(hr)) delete encoder;
    else *handle = encoder;
    return hr;
}
extern "C" HRESULT od_mf_frame(void* handle, const BYTE* src, bool key, BYTE* dst, DWORD capacity, DWORD* size) {
    return static_cast<Encoder*>(handle)->encode(src, key, dst, capacity, size);
}
extern "C" void od_mf_close(void* handle) { delete static_cast<Encoder*>(handle); }
