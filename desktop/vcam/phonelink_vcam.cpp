// PhoneLink Rust Virtual Webcam — Lightweight 64-bit DirectShow Video Capture Source
// Reads 1280x720 bottom-up BGR24 frames from Local\PhoneLinkRustCameraFrame shared memory.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dshow.h>
#include <olectl.h>
#include <initguid.h>
#include <stdint.h>
#include <string.h>

// {E8C6B2A1-4F3A-4E91-9B12-7D3A5F8C2E11}
DEFINE_GUID(CLSID_PhoneLinkRustVCam,
    0xe8c6b2a1, 0x4f3a, 0x4e91, 0x9b, 0x12, 0x7d, 0x3a, 0x5f, 0x8c, 0x2e, 0x11);

static const int CAM_W = 1280;
static const int CAM_H = 720;
static const int CAM_STRIDE = CAM_W * 3;
static const int CAM_BYTES = CAM_W * CAM_H * 3;
static const int SHM_HDR = 16;
static const int SHM_SIZE = SHM_HDR + CAM_BYTES;
static const uint32_t SHM_MAGIC = 0x504C4341; // "PLCA"
static const REFERENCE_TIME FRAME_DURATION = 333333; // ~30 fps

static HMODULE g_hModule = nullptr;
static LONG g_cRefGlobal = 0;

static void FillMediaType(AM_MEDIA_TYPE* pmt) {
    memset(pmt, 0, sizeof(AM_MEDIA_TYPE));
    pmt->majortype = MEDIATYPE_Video;
    pmt->subtype = MEDIASUBTYPE_RGB24;
    pmt->bFixedSizeSamples = TRUE;
    pmt->bTemporalCompression = FALSE;
    pmt->lSampleSize = CAM_BYTES;
    pmt->formattype = FORMAT_VideoInfo;
    pmt->cbFormat = sizeof(VIDEOINFOHEADER);
    pmt->pbFormat = (BYTE*)CoTaskMemAlloc(sizeof(VIDEOINFOHEADER));
    if (pmt->pbFormat) {
        VIDEOINFOHEADER* vih = (VIDEOINFOHEADER*)pmt->pbFormat;
        memset(vih, 0, sizeof(VIDEOINFOHEADER));
        vih->AvgTimePerFrame = FRAME_DURATION;
        vih->bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        vih->bmiHeader.biWidth = CAM_W;
        vih->bmiHeader.biHeight = CAM_H;
        vih->bmiHeader.biPlanes = 1;
        vih->bmiHeader.biBitCount = 24;
        vih->bmiHeader.biCompression = BI_RGB;
        vih->bmiHeader.biSizeImage = CAM_BYTES;
    }
}

static void FreeMediaTypeFields(AM_MEDIA_TYPE* pmt) {
    if (pmt->cbFormat && pmt->pbFormat) {
        CoTaskMemFree(pmt->pbFormat);
        pmt->pbFormat = nullptr;
        pmt->cbFormat = 0;
    }
    if (pmt->pUnk) {
        pmt->pUnk->Release();
        pmt->pUnk = nullptr;
    }
}

class VCamFilter;
class VCamPin;

class VCamEnumMediaTypes : public IEnumMediaTypes {
    LONG m_ref = 1;
    ULONG m_pos = 0;
public:
    VCamEnumMediaTypes(ULONG pos = 0) : m_pos(pos) { InterlockedIncrement(&g_cRefGlobal); }
    ~VCamEnumMediaTypes() { InterlockedDecrement(&g_cRefGlobal); }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IEnumMediaTypes) { *ppv = static_cast<IEnumMediaTypes*>(this); AddRef(); return S_OK; }
        *ppv = nullptr; return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&m_ref); }
    ULONG STDMETHODCALLTYPE Release() override { ULONG r = InterlockedDecrement(&m_ref); if (!r) delete this; return r; }
    HRESULT STDMETHODCALLTYPE Next(ULONG c, AM_MEDIA_TYPE** pp, ULONG* pcFetched) override {
        if (!pp) return E_POINTER;
        ULONG got = 0;
        if (m_pos == 0 && c > 0) {
            AM_MEDIA_TYPE* mt = (AM_MEDIA_TYPE*)CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE));
            if (!mt) return E_OUTOFMEMORY;
            FillMediaType(mt);
            pp[0] = mt;
            m_pos = 1;
            got = 1;
        }
        if (pcFetched) *pcFetched = got;
        return (got == c) ? S_OK : S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE Skip(ULONG c) override { m_pos += c; return (m_pos <= 1) ? S_OK : S_FALSE; }
    HRESULT STDMETHODCALLTYPE Reset() override { m_pos = 0; return S_OK; }
    HRESULT STDMETHODCALLTYPE Clone(IEnumMediaTypes** pp) override {
        if (!pp) return E_POINTER;
        *pp = new VCamEnumMediaTypes(m_pos);
        return S_OK;
    }
};

class VCamPin : public IPin, public IAMStreamConfig, public IKsPropertySet {
    LONG m_ref = 1;
    VCamFilter* m_filter = nullptr;
    IPin* m_connected = nullptr;
    IMemInputPin* m_memInput = nullptr;
    IMemAllocator* m_alloc = nullptr;
    AM_MEDIA_TYPE m_mt = {};
    HANDLE m_thread = nullptr;
    volatile LONG m_running = 0;

    static DWORD WINAPI StreamThreadProc(LPVOID param) {
        return static_cast<VCamPin*>(param)->RunLoop();
    }

    DWORD RunLoop() {
        HANDLE hMap = nullptr;
        const uint8_t* view = nullptr;
        REFERENCE_TIME tNow = 0;
        while (InterlockedCompareExchange(&m_running, 1, 1) == 1) {
            if (!view) {
                hMap = OpenFileMappingW(FILE_MAP_READ, FALSE, L"Local\\PhoneLinkRustCameraFrame");
                if (hMap) view = (const uint8_t*)MapViewOfFile(hMap, FILE_MAP_READ, 0, 0, SHM_SIZE);
            }
            if (m_alloc && m_memInput) {
                IMediaSample* pSample = nullptr;
                if (SUCCEEDED(m_alloc->GetBuffer(&pSample, nullptr, nullptr, 0)) && pSample) {
                    BYTE* dst = nullptr;
                    if (SUCCEEDED(pSample->GetPointer(&dst)) && dst && pSample->GetSize() >= CAM_BYTES) {
                        bool copied = false;
                        if (view) {
                            const uint32_t* hdr = (const uint32_t*)view;
                            if (hdr[0] == SHM_MAGIC && hdr[1] == (uint32_t)CAM_W && hdr[2] == (uint32_t)CAM_H) {
                                memcpy(dst, view + SHM_HDR, CAM_BYTES);
                                copied = true;
                            }
                        }
                        if (!copied) {
                            // Sleek dark slate standby frame (#1A1D24)
                            for (int i = 0; i < CAM_BYTES; i += 3) {
                                dst[i] = 36; dst[i + 1] = 29; dst[i + 2] = 26;
                            }
                        }
                        pSample->SetActualDataLength(CAM_BYTES);
                        REFERENCE_TIME tEnd = tNow + FRAME_DURATION;
                        pSample->SetTime(&tNow, &tEnd);
                        pSample->SetSyncPoint(TRUE);
                        tNow = tEnd;
                        m_memInput->Receive(pSample);
                    }
                    pSample->Release();
                }
            }
            Sleep(33);
        }
        if (view) UnmapViewOfFile(view);
        if (hMap) CloseHandle(hMap);
        return 0;
    }

public:
    VCamPin(VCamFilter* f) : m_filter(f) {
        InterlockedIncrement(&g_cRefGlobal);
        FillMediaType(&m_mt);
    }
    ~VCamPin() {
        StopStream();
        Disconnect();
        FreeMediaTypeFields(&m_mt);
        InterlockedDecrement(&g_cRefGlobal);
    }

    void StartStream() {
        if (InterlockedCompareExchange(&m_running, 1, 0) == 0) {
            if (m_alloc) m_alloc->Commit();
            m_thread = CreateThread(nullptr, 0, StreamThreadProc, this, 0, nullptr);
        }
    }
    void StopStream() {
        if (InterlockedExchange(&m_running, 0) == 1) {
            if (m_alloc) m_alloc->Decommit();
            if (m_thread) { WaitForSingleObject(m_thread, 2000); CloseHandle(m_thread); m_thread = nullptr; }
        }
    }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IPin) { *ppv = static_cast<IPin*>(this); AddRef(); return S_OK; }
        if (riid == IID_IAMStreamConfig) { *ppv = static_cast<IAMStreamConfig*>(this); AddRef(); return S_OK; }
        if (riid == IID_IKsPropertySet) { *ppv = static_cast<IKsPropertySet*>(this); AddRef(); return S_OK; }
        *ppv = nullptr; return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&m_ref); }
    ULONG STDMETHODCALLTYPE Release() override { ULONG r = InterlockedDecrement(&m_ref); if (!r) delete this; return r; }

    HRESULT STDMETHODCALLTYPE Connect(IPin* pReceivePin, const AM_MEDIA_TYPE* pmt) override {
        if (!pReceivePin) return E_POINTER;
        if (m_connected) return VFW_E_ALREADY_CONNECTED;
        if (pmt && pmt->majortype != GUID_NULL && pmt->majortype != MEDIATYPE_Video) return VFW_E_TYPE_NOT_ACCEPTED;
        HRESULT hr = pReceivePin->ReceiveConnection(this, &m_mt);
        if (FAILED(hr)) return hr;
        m_connected = pReceivePin;
        m_connected->AddRef();
        if (SUCCEEDED(pReceivePin->QueryInterface(IID_IMemInputPin, (void**)&m_memInput)) && m_memInput) {
            if (FAILED(m_memInput->GetAllocator(&m_alloc)) || !m_alloc) {
                CoCreateInstance(CLSID_MemoryAllocator, nullptr, CLSCTX_INPROC_SERVER, IID_IMemAllocator, (void**)&m_alloc);
            }
            if (m_alloc) {
                ALLOCATOR_PROPERTIES req = { 2, CAM_BYTES, 1, 0 }, actual = {};
                m_alloc->SetProperties(&req, &actual);
                m_memInput->NotifyAllocator(m_alloc, FALSE);
            }
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE ReceiveConnection(IPin*, const AM_MEDIA_TYPE*) override { return E_UNEXPECTED; }
    HRESULT STDMETHODCALLTYPE Disconnect() override {
        if (m_alloc) { m_alloc->Release(); m_alloc = nullptr; }
        if (m_memInput) { m_memInput->Release(); m_memInput = nullptr; }
        if (m_connected) { m_connected->Release(); m_connected = nullptr; return S_OK; }
        return S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE ConnectedTo(IPin** pPin) override {
        if (!pPin) return E_POINTER;
        *pPin = m_connected;
        if (m_connected) { m_connected->AddRef(); return S_OK; }
        return VFW_E_NOT_CONNECTED;
    }
    HRESULT STDMETHODCALLTYPE ConnectionMediaType(AM_MEDIA_TYPE* pmt) override {
        if (!pmt) return E_POINTER;
        if (!m_connected) return VFW_E_NOT_CONNECTED;
        FillMediaType(pmt);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryPinInfo(PIN_INFO* pInfo) override;
    HRESULT STDMETHODCALLTYPE QueryDirection(PIN_DIRECTION* pPinDir) override {
        if (!pPinDir) return E_POINTER;
        *pPinDir = PINDIR_OUTPUT;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryId(LPWSTR* Id) override {
        if (!Id) return E_POINTER;
        *Id = (LPWSTR)CoTaskMemAlloc(16);
        wcscpy_s(*Id, 8, L"Capture");
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryAccept(const AM_MEDIA_TYPE* pmt) override {
        if (!pmt) return E_POINTER;
        return (pmt->majortype == MEDIATYPE_Video && pmt->subtype == MEDIASUBTYPE_RGB24) ? S_OK : S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE EnumMediaTypes(IEnumMediaTypes** ppEnum) override {
        if (!ppEnum) return E_POINTER;
        *ppEnum = new VCamEnumMediaTypes();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryInternalConnections(IPin**, ULONG*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE EndOfStream() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE BeginFlush() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE EndFlush() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE NewSegment(REFERENCE_TIME, REFERENCE_TIME, double) override { return S_OK; }

    // IAMStreamConfig
    HRESULT STDMETHODCALLTYPE SetFormat(AM_MEDIA_TYPE*) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE GetFormat(AM_MEDIA_TYPE** ppmt) override {
        if (!ppmt) return E_POINTER;
        *ppmt = (AM_MEDIA_TYPE*)CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE));
        FillMediaType(*ppmt);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetNumberOfCapabilities(int* piCount, int* piSize) override {
        if (!piCount || !piSize) return E_POINTER;
        *piCount = 1; *piSize = sizeof(VIDEO_STREAM_CONFIG_CAPS);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetStreamCaps(int iIndex, AM_MEDIA_TYPE** ppmt, BYTE* pSCC) override {
        if (iIndex != 0) return S_FALSE;
        if (!ppmt || !pSCC) return E_POINTER;
        *ppmt = (AM_MEDIA_TYPE*)CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE));
        FillMediaType(*ppmt);
        VIDEO_STREAM_CONFIG_CAPS* caps = (VIDEO_STREAM_CONFIG_CAPS*)pSCC;
        memset(caps, 0, sizeof(VIDEO_STREAM_CONFIG_CAPS));
        caps->guid = FORMAT_VideoInfo;
        caps->VideoStandard = AnalogVideo_None;
        caps->InputSize = { CAM_W, CAM_H };
        caps->MinCroppingSize = { CAM_W, CAM_H };
        caps->MaxCroppingSize = { CAM_W, CAM_H };
        caps->MinOutputSize = { CAM_W, CAM_H };
        caps->MaxOutputSize = { CAM_W, CAM_H };
        caps->MinFrameInterval = FRAME_DURATION;
        caps->MaxFrameInterval = FRAME_DURATION * 2;
        caps->MinBitsPerSecond = CAM_BYTES * 8 * 15;
        caps->MaxBitsPerSecond = CAM_BYTES * 8 * 30;
        return S_OK;
    }

    // IKsPropertySet (identifies pin as PIN_CATEGORY_CAPTURE)
    HRESULT STDMETHODCALLTYPE Set(REFGUID, DWORD, LPVOID, DWORD, LPVOID, DWORD) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Get(REFGUID guidPropSet, DWORD dwPropID, LPVOID, DWORD, LPVOID pPropData, DWORD cbPropData, DWORD* pcbReturned) override {
        if (guidPropSet != AMPROPSETID_Pin || dwPropID != AMPROPERTY_PIN_CATEGORY) return E_PROP_SET_UNSUPPORTED;
        if (pcbReturned) *pcbReturned = sizeof(GUID);
        if (!pPropData) return S_OK;
        if (cbPropData < sizeof(GUID)) return E_UNEXPECTED;
        *(GUID*)pPropData = PIN_CATEGORY_CAPTURE;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QuerySupported(REFGUID guidPropSet, DWORD dwPropID, DWORD* pTypeSupport) override {
        if (guidPropSet != AMPROPSETID_Pin || dwPropID != AMPROPERTY_PIN_CATEGORY) return E_PROP_SET_UNSUPPORTED;
        if (pTypeSupport) *pTypeSupport = KSPROPERTY_SUPPORT_GET;
        return S_OK;
    }
};

class VCamEnumPins : public IEnumPins {
    LONG m_ref = 1;
    IPin* m_pin = nullptr;
    ULONG m_pos = 0;
public:
    VCamEnumPins(IPin* p, ULONG pos = 0) : m_pin(p), m_pos(pos) { if (m_pin) m_pin->AddRef(); InterlockedIncrement(&g_cRefGlobal); }
    ~VCamEnumPins() { if (m_pin) m_pin->Release(); InterlockedDecrement(&g_cRefGlobal); }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IEnumPins) { *ppv = static_cast<IEnumPins*>(this); AddRef(); return S_OK; }
        *ppv = nullptr; return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&m_ref); }
    ULONG STDMETHODCALLTYPE Release() override { ULONG r = InterlockedDecrement(&m_ref); if (!r) delete this; return r; }
    HRESULT STDMETHODCALLTYPE Next(ULONG c, IPin** pp, ULONG* pcFetched) override {
        if (!pp) return E_POINTER;
        ULONG got = 0;
        if (m_pos == 0 && c > 0 && m_pin) { pp[0] = m_pin; m_pin->AddRef(); m_pos = 1; got = 1; }
        if (pcFetched) *pcFetched = got;
        return (got == c) ? S_OK : S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE Skip(ULONG c) override { m_pos += c; return (m_pos <= 1) ? S_OK : S_FALSE; }
    HRESULT STDMETHODCALLTYPE Reset() override { m_pos = 0; return S_OK; }
    HRESULT STDMETHODCALLTYPE Clone(IEnumPins** pp) override { if (!pp) return E_POINTER; *pp = new VCamEnumPins(m_pin, m_pos); return S_OK; }
};

class VCamFilter : public IBaseFilter {
    LONG m_ref = 1;
    FILTER_STATE m_state = State_Stopped;
    IFilterGraph* m_graph = nullptr;
    IReferenceClock* m_clock = nullptr;
    WCHAR m_name[128] = L"PhoneLink Rust Camera";
    VCamPin* m_pin = nullptr;
public:
    VCamFilter() { InterlockedIncrement(&g_cRefGlobal); m_pin = new VCamPin(this); }
    ~VCamFilter() {
        if (m_pin) { m_pin->StopStream(); m_pin->Release(); m_pin = nullptr; }
        if (m_clock) { m_clock->Release(); m_clock = nullptr; }
        InterlockedDecrement(&g_cRefGlobal);
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IPersist || riid == IID_IMediaFilter || riid == IID_IBaseFilter) {
            *ppv = static_cast<IBaseFilter*>(this); AddRef(); return S_OK;
        }
        *ppv = nullptr; return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&m_ref); }
    ULONG STDMETHODCALLTYPE Release() override { ULONG r = InterlockedDecrement(&m_ref); if (!r) delete this; return r; }
    HRESULT STDMETHODCALLTYPE GetClassID(CLSID* pClsID) override { if (!pClsID) return E_POINTER; *pClsID = CLSID_PhoneLinkRustVCam; return S_OK; }
    HRESULT STDMETHODCALLTYPE Stop() override { m_state = State_Stopped; if (m_pin) m_pin->StopStream(); return S_OK; }
    HRESULT STDMETHODCALLTYPE Pause() override { m_state = State_Paused; if (m_pin) m_pin->StartStream(); return S_OK; }
    HRESULT STDMETHODCALLTYPE Run(REFERENCE_TIME) override { m_state = State_Running; if (m_pin) m_pin->StartStream(); return S_OK; }
    HRESULT STDMETHODCALLTYPE GetState(DWORD, FILTER_STATE* State) override { if (!State) return E_POINTER; *State = m_state; return S_OK; }
    HRESULT STDMETHODCALLTYPE SetSyncSource(IReferenceClock* pClock) override {
        if (m_clock) m_clock->Release();
        m_clock = pClock;
        if (m_clock) m_clock->AddRef();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetSyncSource(IReferenceClock** pClock) override {
        if (!pClock) return E_POINTER;
        *pClock = m_clock;
        if (m_clock) m_clock->AddRef();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE EnumPins(IEnumPins** ppEnum) override {
        if (!ppEnum) return E_POINTER;
        *ppEnum = new VCamEnumPins(m_pin);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE FindPin(LPCWSTR Id, IPin** ppPin) override {
        if (!ppPin) return E_POINTER;
        if (Id && wcscmp(Id, L"Capture") == 0) { *ppPin = m_pin; m_pin->AddRef(); return S_OK; }
        *ppPin = nullptr; return VFW_E_NOT_FOUND;
    }
    HRESULT STDMETHODCALLTYPE QueryFilterInfo(FILTER_INFO* pInfo) override {
        if (!pInfo) return E_POINTER;
        wcscpy_s(pInfo->achName, m_name);
        pInfo->pGraph = m_graph;
        if (m_graph) m_graph->AddRef();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE JoinFilterGraph(IFilterGraph* pGraph, LPCWSTR pName) override {
        m_graph = pGraph;
        if (pName) wcscpy_s(m_name, pName);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryVendorInfo(LPWSTR*) override { return E_NOTIMPL; }
};

HRESULT STDMETHODCALLTYPE VCamPin::QueryPinInfo(PIN_INFO* pInfo) {
    if (!pInfo) return E_POINTER;
    pInfo->pFilter = m_filter;
    if (m_filter) m_filter->AddRef();
    pInfo->dir = PINDIR_OUTPUT;
    wcscpy_s(pInfo->achName, L"Capture");
    return S_OK;
}

class VCamClassFactory : public IClassFactory {
    LONG m_ref = 1;
public:
    VCamClassFactory() { InterlockedIncrement(&g_cRefGlobal); }
    ~VCamClassFactory() { InterlockedDecrement(&g_cRefGlobal); }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IClassFactory) { *ppv = static_cast<IClassFactory*>(this); AddRef(); return S_OK; }
        *ppv = nullptr; return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&m_ref); }
    ULONG STDMETHODCALLTYPE Release() override { ULONG r = InterlockedDecrement(&m_ref); if (!r) delete this; return r; }
    HRESULT STDMETHODCALLTYPE CreateInstance(IUnknown* pUnkOuter, REFIID riid, void** ppv) override {
        if (pUnkOuter) return CLASS_E_NOAGGREGATION;
        VCamFilter* f = new VCamFilter();
        HRESULT hr = f->QueryInterface(riid, ppv);
        f->Release();
        return hr;
    }
    HRESULT STDMETHODCALLTYPE LockServer(BOOL fLock) override {
        if (fLock) InterlockedIncrement(&g_cRefGlobal); else InterlockedDecrement(&g_cRefGlobal);
        return S_OK;
    }
};

BOOL APIENTRY DllMain(HMODULE hModule, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) { g_hModule = hModule; DisableThreadLibraryCalls(hModule); }
    return TRUE;
}

STDAPI DllCanUnloadNow() { return (g_cRefGlobal == 0) ? S_OK : S_FALSE; }

STDAPI DllGetClassObject(REFCLSID rclsid, REFIID riid, LPVOID* ppv) {
    if (rclsid != CLSID_PhoneLinkRustVCam) return CLASS_E_CLASSNOTAVAILABLE;
    VCamClassFactory* cf = new VCamClassFactory();
    HRESULT hr = cf->QueryInterface(riid, ppv);
    cf->Release();
    return hr;
}

STDAPI DllRegisterServer() {
    WCHAR dllPath[MAX_PATH] = {};
    GetModuleFileNameW(g_hModule, dllPath, MAX_PATH);
    WCHAR clsidStr[64] = {};
    StringFromGUID2(CLSID_PhoneLinkRustVCam, clsidStr, 64);

    // Register COM InprocServer32 (HKLM when elevated, fallback HKCU)
    WCHAR keyPath[256] = {};
    wsprintfW(keyPath, L"Software\\Classes\\CLSID\\%s", clsidStr);
    HKEY hKey = nullptr;
    HKEY root = HKEY_LOCAL_MACHINE;
    if (RegCreateKeyExW(root, keyPath, 0, nullptr, 0, KEY_WRITE, nullptr, &hKey, nullptr) != ERROR_SUCCESS) {
        root = HKEY_CURRENT_USER;
        if (RegCreateKeyExW(root, keyPath, 0, nullptr, 0, KEY_WRITE, nullptr, &hKey, nullptr) != ERROR_SUCCESS) return E_ACCESSDENIED;
    }
    const WCHAR* name = L"PhoneLink Rust Camera";
    RegSetValueExW(hKey, nullptr, 0, REG_SZ, (const BYTE*)name, (DWORD)((wcslen(name) + 1) * sizeof(WCHAR)));
    HKEY hInproc = nullptr;
    if (RegCreateKeyExW(hKey, L"InprocServer32", 0, nullptr, 0, KEY_WRITE, nullptr, &hInproc, nullptr) == ERROR_SUCCESS) {
        RegSetValueExW(hInproc, nullptr, 0, REG_SZ, (const BYTE*)dllPath, (DWORD)((wcslen(dllPath) + 1) * sizeof(WCHAR)));
        const WCHAR* tm = L"Both";
        RegSetValueExW(hInproc, L"ThreadingModel", 0, REG_SZ, (const BYTE*)tm, (DWORD)((wcslen(tm) + 1) * sizeof(WCHAR)));
        RegCloseKey(hInproc);
    }
    RegCloseKey(hKey);

    CoInitialize(nullptr);
    IFilterMapper2* pFM2 = nullptr;
    HRESULT hr = CoCreateInstance(CLSID_FilterMapper2, nullptr, CLSCTX_INPROC_SERVER, IID_IFilterMapper2, (void**)&pFM2);
    if (SUCCEEDED(hr) && pFM2) {
        REGPINTYPES pinTypes = { &MEDIATYPE_Video, &MEDIASUBTYPE_RGB24 };
        REGFILTERPINS2 pin2 = { REG_PINFLAG_B_OUTPUT, 1, 1, &pinTypes, 0, nullptr, &PIN_CATEGORY_CAPTURE };
        REGFILTER2 rf2 = {};
        rf2.dwVersion = 2;
        rf2.dwMerit = MERIT_DO_NOT_USE;
        rf2.cPins2 = 1;
        rf2.rgPins2 = &pin2;
        hr = pFM2->RegisterFilter(CLSID_PhoneLinkRustVCam, name, nullptr, &CLSID_VideoInputDeviceCategory, name, &rf2);
        pFM2->Release();
    }
    CoUninitialize();
    return hr;
}

STDAPI DllUnregisterServer() {
    CoInitialize(nullptr);
    IFilterMapper2* pFM2 = nullptr;
    if (SUCCEEDED(CoCreateInstance(CLSID_FilterMapper2, nullptr, CLSCTX_INPROC_SERVER, IID_IFilterMapper2, (void**)&pFM2)) && pFM2) {
        pFM2->UnregisterFilter(&CLSID_VideoInputDeviceCategory, L"PhoneLink Rust Camera", CLSID_PhoneLinkRustVCam);
        pFM2->Release();
    }
    CoUninitialize();
    WCHAR clsidStr[64] = {};
    StringFromGUID2(CLSID_PhoneLinkRustVCam, clsidStr, 64);
    WCHAR keyPath[256] = {};
    wsprintfW(keyPath, L"Software\\Classes\\CLSID\\%s", clsidStr);
    RegDeleteTreeW(HKEY_LOCAL_MACHINE, keyPath);
    RegDeleteTreeW(HKEY_CURRENT_USER, keyPath);
    return S_OK;
}
