// Exercises the real Windows TSF context and edit locks without registration or
// opening a window by default. --visual also exercises deferred layout and
// leaves an interactive candidate window open for inspection.
#include <windows.h>
#include <msctf.h>
#include <textstor.h>
#include <initguid.h>
#include <inputscope.h>
#include <psapi.h>
#include <wrl/client.h>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <memory>
#include <string>
#include <thread>
#include "identity.h"
using Microsoft::WRL::ComPtr;
struct ScopeProbe {
    bool unavailable = false;
    unsigned failedQueries = 0;
};
enum class ScopeAttribute { Value, Empty, Missing };
class Scope final : public ITfInputScope {
    ULONG refs_ = 1;
    InputScope scope_;
    std::shared_ptr<ScopeProbe> probe_;
public:
    Scope(InputScope scope, const std::shared_ptr<ScopeProbe>& probe) : scope_(scope), probe_(probe) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void** out) override {
        *out = nullptr; if(iid != IID_IUnknown && iid != IID_ITfInputScope) return E_NOINTERFACE;
        *out = static_cast<ITfInputScope*>(this); AddRef(); return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs_; }
    ULONG STDMETHODCALLTYPE Release() override { auto refs=--refs_; if(!refs) delete this; return refs; }
    HRESULT STDMETHODCALLTYPE GetInputScopes(InputScope** out,UINT* count) override {
        *out = nullptr;
        *count = 0;
        if (probe_ && probe_->unavailable) {
            ++probe_->failedQueries;
            return E_FAIL;
        }
        *out=static_cast<InputScope*>(CoTaskMemAlloc(sizeof(InputScope))); if(!*out)return E_OUTOFMEMORY;
        **out=scope_; *count=1; return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetPhrase(BSTR**,UINT*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetRegularExpression(BSTR*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetSRGS(BSTR*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetXML(BSTR*) override { return E_NOTIMPL; }
};
#include "thread_proxy.h"
#include "local_notify.h"
class Store final : public ITextStoreACP {
    long refs_ = 1;
    ComPtr<ITextStoreACPSink> sink_;
public:
    std::wstring text;
    HWND window = nullptr;
    bool layoutReady = false;
    bool readOnly = false;
    DWORD staticFlags = 0;
    InputScope inputScope = IS_DEFAULT;
    ScopeAttribute scopeAttribute = ScopeAttribute::Value;
    bool scopeRequested = false;
    std::shared_ptr<ScopeProbe> scopeProbe;
    LONG privacyBoundary = 0;
    unsigned prefixReads = 0, prefixReadsBeforeWrite = 0, textWrites = 0, unchangedWrites = 0;
    void setReadOnly(bool value) {
        readOnly = value;
        if (sink_) sink_->OnStatusChange(TS_SD_READONLY);
    }
    void layoutChanged() { if (sink_) sink_->OnLayoutChange(TS_LC_CHANGE,1); }
    void scopeChanged(InputScope value) { inputScope=value; if(sink_)sink_->OnAttrsChange(0,LONG(text.size()),1,&GUID_PROP_INPUTSCOPE); }
    void externalCaret(LONG at) { selection.acpStart = selection.acpEnd = at; if (sink_) sink_->OnSelectionChange(); }
    void externalText(const std::wstring& value) {
        TS_TEXTCHANGE change{0,(LONG)text.size(),(LONG)value.size()};
        text=value; selection.acpStart=selection.acpEnd=change.acpNewEnd;
        if(sink_){sink_->OnTextChange(0,&change);sink_->OnSelectionChange();}
    }
    TS_SELECTION_ACP selection{0,0,{TS_AE_NONE,FALSE}};
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void** out) override { *out = nullptr; if (iid != IID_IUnknown && iid != IID_ITextStoreACP) return E_NOINTERFACE; *out = this; AddRef(); return S_OK; }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&refs_); }
    ULONG STDMETHODCALLTYPE Release() override { auto n = InterlockedDecrement(&refs_); if (!n) delete this; return n; }
    HRESULT STDMETHODCALLTYPE AdviseSink(REFIID iid, IUnknown* sink, DWORD) override { if (iid != IID_ITextStoreACPSink) return E_NOINTERFACE; return sink->QueryInterface(IID_PPV_ARGS(&sink_)); }
    HRESULT STDMETHODCALLTYPE UnadviseSink(IUnknown*) override { sink_.Reset(); return S_OK; }
    HRESULT STDMETHODCALLTYPE RequestLock(DWORD flags, HRESULT* result) override { if (!sink_) return E_FAIL; *result = sink_->OnLockGranted(flags); return S_OK; }
    HRESULT STDMETHODCALLTYPE GetStatus(TS_STATUS* out) override { *out = {readOnly?DWORD(TS_SD_READONLY):DWORD(0),staticFlags}; return S_OK; }
    HRESULT STDMETHODCALLTYPE QueryInsert(LONG start, LONG end, ULONG, LONG* a, LONG* b) override { *a = start; *b = end; return S_OK; }
    HRESULT STDMETHODCALLTYPE GetSelection(ULONG, ULONG count, TS_SELECTION_ACP* out, ULONG* fetched) override { *fetched = count ? 1 : 0; if (count) *out = selection; return S_OK; }
    HRESULT STDMETHODCALLTYPE SetSelection(ULONG count, const TS_SELECTION_ACP* value) override { if (count != 1) return E_INVALIDARG; selection = *value; return S_OK; }
    HRESULT STDMETHODCALLTYPE GetText(LONG start, LONG end, WCHAR* plain, ULONG capacity, ULONG* count, TS_RUNINFO* runs, ULONG runCapacity, ULONG* runCount, LONG* next) override {
        if (capacity && start < privacyBoundary) {
            ++prefixReads;
            if (textWrites == 0) ++prefixReadsBeforeWrite;
        }
        if (end == -1) end = (LONG)text.size(); if (start < 0 || end < start || end > (LONG)text.size()) return TS_E_INVALIDPOS;
        *count = std::min<ULONG>(capacity,end-start); if (*count) std::copy_n(text.data()+start,*count,plain);
        *runCount = runCapacity ? 1 : 0; if (runCapacity) runs[0] = {*count,TS_RT_PLAIN}; *next = start + *count; return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetText(DWORD, LONG start, LONG end, const WCHAR* value, ULONG count, TS_TEXTCHANGE* change) override {
        if (start < 0 || end < start || end > (LONG)text.size()) return TS_E_INVALIDPOS;
        ++textWrites; if(text.substr(start,end-start)==std::wstring(value,count)) ++unchangedWrites;
        text.replace(start,end-start,value,count); *change = {start,end,start+(LONG)count};
        if (window) InvalidateRect(window,nullptr,TRUE);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetFormattedText(LONG,LONG,IDataObject**) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetEmbedded(LONG,REFGUID,REFIID,IUnknown**) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE QueryInsertEmbedded(const GUID*,const FORMATETC*,BOOL* out) override { *out = FALSE; return S_OK; }
    HRESULT STDMETHODCALLTYPE InsertEmbedded(DWORD,LONG,LONG,IDataObject*,TS_TEXTCHANGE*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE InsertTextAtSelection(DWORD flags,const WCHAR* value,ULONG count,LONG* start,LONG* end,TS_TEXTCHANGE* change) override {
        if (start) *start = selection.acpStart; if (end) *end = selection.acpEnd;
        if (flags & TS_IAS_QUERYONLY) return S_OK;
        auto hr = SetText(0,selection.acpStart,selection.acpEnd,value,count,change);
        selection.acpStart = selection.acpEnd = change->acpNewEnd;
        if (end) *end = change->acpNewEnd; return hr;
    }
    HRESULT STDMETHODCALLTYPE InsertEmbeddedAtSelection(DWORD,IDataObject*,LONG*,LONG*,TS_TEXTCHANGE*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE RequestSupportedAttrs(DWORD,ULONG count,const TS_ATTRID* ids) override {
        scopeRequested=count && std::find(ids,ids+count,GUID_PROP_INPUTSCOPE)!=ids+count; return S_OK;
    }
    HRESULT STDMETHODCALLTYPE RequestAttrsAtPosition(LONG,ULONG count,const TS_ATTRID* ids,DWORD flags) override { return RequestSupportedAttrs(flags,count,ids); }
    HRESULT STDMETHODCALLTYPE RequestAttrsTransitioningAtPosition(LONG,ULONG,const TS_ATTRID*,DWORD) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE FindNextAttrTransition(LONG,LONG halt,ULONG,const TS_ATTRID*,DWORD,LONG* next,BOOL* found,LONG* offset) override { *next = halt; *found = FALSE; *offset = 0; return S_OK; }
    HRESULT STDMETHODCALLTYPE RetrieveRequestedAttrs(ULONG capacity,TS_ATTRVAL* out,ULONG* fetched) override {
        *fetched=0; if(capacity && scopeRequested) {
            scopeRequested = false;
            if (scopeAttribute == ScopeAttribute::Missing) return S_OK;
            out[0] = {};
            out[0].idAttr = GUID_PROP_INPUTSCOPE;
            if (scopeAttribute == ScopeAttribute::Value) {
                out[0].varValue.vt = VT_UNKNOWN;
                out[0].varValue.punkVal = new Scope(inputScope, scopeProbe);
            }
            *fetched = 1;
        } return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetEndACP(LONG* out) override { *out = (LONG)text.size(); return S_OK; }
    HRESULT STDMETHODCALLTYPE GetActiveView(TsViewCookie* out) override { *out = 1; return S_OK; }
    HRESULT STDMETHODCALLTYPE GetACPFromPoint(TsViewCookie,const POINT*,DWORD,LONG*) override { return TS_E_NOLAYOUT; }
    HRESULT STDMETHODCALLTYPE GetTextExt(TsViewCookie,LONG start,LONG,RECT* out,BOOL* clipped) override {
        if (!layoutReady || !window) return TS_E_NOLAYOUT;
        POINT point{24 + start * 24,80}; ClientToScreen(window,&point);
        *out = {point.x,point.y,point.x+1,point.y+26}; *clipped = FALSE; return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetScreenExt(TsViewCookie,RECT* out) override { *out = {}; return S_OK; }
    HRESULT STDMETHODCALLTYPE GetWnd(TsViewCookie,HWND* out) override { *out = window; return S_OK; }
};
Store* visibleStore = nullptr;
ITfKeyEventSink* visibleKeys = nullptr;
ITfContext* visibleContext = nullptr;
LRESULT CALLBACK testProcedure(HWND window, UINT message, WPARAM key, LPARAM flags) {
    if (message == WM_KEYDOWN && visibleKeys) {
        BOOL eaten = FALSE; visibleKeys->OnKeyDown(visibleContext,key,flags,&eaten);
        if (eaten) return 0;
    }
    if (message == WM_PAINT && visibleStore) {
        PAINTSTRUCT paint{}; HDC dc = BeginPaint(window,&paint);
        SetBkMode(dc,TRANSPARENT);
        const wchar_t* label = L"輕羽注音原生 TSF 測試：方向鍵、數字、空白、Enter、Esc";
        TextOutW(dc,24,24,label,(int)wcslen(label));
        TextOutW(dc,24,80,visibleStore->text.data(),(int)visibleStore->text.size());
        EndPaint(window,&paint); return 0;
    }
    if (message == WM_CLOSE) { ShowWindow(window,SW_HIDE); PostQuitMessage(0); return 0; }
    return DefWindowProcW(window,message,key,flags);
}
void require(bool condition, int check) { if (!condition) { std::printf("TSF check %d failed\n",check); std::fflush(stdout); ExitProcess(check); } }
int wmain(int argc, wchar_t** argv) {
    require(argc == 2 || (argc == 3 && (std::wstring(argv[2]) == L"--visual" || std::wstring(argv[2]) == L"--shanjie" || std::wstring(argv[2]) == L"--cold-start" || std::wstring(argv[2]) == L"--zhuyin-only")),1);
    bool visual = argc == 3 && std::wstring(argv[2]) == L"--visual";
    bool original = argc == 3 && std::wstring(argv[2]) == L"--shanjie";
    bool cold = argc == 3 && std::wstring(argv[2]) == L"--cold-start";
    bool zhuyinOnly = argc == 3 && std::wstring(argv[2]) == L"--zhuyin-only";
    if(!visual) {
        auto desktopName=L"Shanjie.Smoke."+std::to_wstring(GetCurrentProcessId());
        auto desktop=CreateDesktopW(desktopName.c_str(),nullptr,nullptr,0,GENERIC_ALL,nullptr);
        require(desktop!=nullptr&&SetThreadDesktop(desktop),980);
        std::puts("PRIVATE DESKTOP ready (never switched)");std::fflush(stdout);
    }
    require(SUCCEEDED(CoInitializeEx(nullptr,COINIT_APARTMENTTHREADED)),2);
    HMODULE dll = LoadLibraryW(argv[1]); require(dll != nullptr,3);
    auto factoryFn = (HRESULT (WINAPI*)(REFCLSID,REFIID,void**))GetProcAddress(dll,"DllGetClassObject"); require(factoryFn != nullptr,4);
    ComPtr<IClassFactory> factory; require(SUCCEEDED(factoryFn(ServiceId,IID_PPV_ARGS(&factory))),5);
    ComPtr<ITfTextInputProcessorEx> service; require(SUCCEEDED(factory->CreateInstance(nullptr,IID_PPV_ARGS(&service))),6);
    ComPtr<ITfThreadMgr> thread; require(SUCCEEDED(CoCreateInstance(CLSID_TF_ThreadMgr,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&thread))),7);
    TfClientId client = TF_CLIENTID_NULL;
    if(visual) {require(SUCCEEDED(thread->Activate(&client)),8);}
    else {ComPtr<ITfThreadMgrEx> extended;require(SUCCEEDED(thread.As(&extended))&&SUCCEEDED(extended->ActivateEx(&client,TF_TMAE_NOACTIVATETIP|TF_TMAE_NOACTIVATEKEYBOARDLAYOUT)),8);}
    ComPtr<ITfDocumentMgr> document; require(SUCCEEDED(thread->CreateDocumentMgr(&document)),9);
    ComPtr<Store> store; store.Attach(new Store);
    if (visual) {
        WNDCLASSW wc{}; wc.lpfnWndProc = testProcedure; wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"ShanjieVisualTest"; wc.hbrBackground = GetSysColorBrush(COLOR_WINDOW);
        RegisterClassW(&wc); visibleStore = store.Get();
        store->window = CreateWindowW(wc.lpszClassName,L"輕羽注音候選窗測試",WS_OVERLAPPEDWINDOW,120,120,1000,400,nullptr,nullptr,wc.hInstance,nullptr);
        require(store->window != nullptr,60); ShowWindow(store->window,SW_SHOW);
    }
    ComPtr<ITfContext> context; TfEditCookie cookie;
    require(SUCCEEDED(document->CreateContext(client,0,store.Get(),&context,&cookie)),10);
    require(SUCCEEDED(document->Push(context.Get())),11); require(SUCCEEDED(thread->SetFocus(document.Get())),12);
    if (visual) {
        ComPtr<ITfDocumentMgr> previous;
        require(SUCCEEDED(thread->AssociateFocus(store->window,document.Get(),&previous)),63);
        SetForegroundWindow(store->window);
    }
    ComPtr<ITfClientId> identifiers; TfClientId serviceClient = TF_CLIENTID_NULL;
    require(SUCCEEDED(thread.As(&identifiers)) && SUCCEEDED(identifiers->GetClientId(ServiceId,&serviceClient)),15);
    ComPtr<ThreadProxy> proxy; proxy.Attach(new ThreadProxy(thread.Get()));
    using Clock = std::chrono::steady_clock;
    auto started = Clock::now();
    HRESULT activation = service->ActivateEx(proxy.Get(),serviceClient,TF_TMAE_UIELEMENTENABLEDONLY);
    std::printf("TSF activation: %.3f ms\n",std::chrono::duration<double,std::milli>(Clock::now()-started).count());
    if (FAILED(activation)) std::printf("Activation HRESULT %08lx\n",(unsigned long)activation);
    if (FAILED(activation)) {
        auto error = reinterpret_cast<const char*(__cdecl*)()>(GetProcAddress(dll,"sj_error"));
        if (error) std::printf("Rust activation detail: %s\n",error());
    }
    require(SUCCEEDED(activation),13);
    auto residentStatus = (unsigned long long (__cdecl*)())GetProcAddress(dll,"sj_resident_status");
    auto liveObjects = (unsigned (__cdecl*)())GetProcAddress(dll,"sj_tsf_objects");
    require(residentStatus && liveObjects,460);
    auto waitPreload = [&](unsigned minimumLoads=0) {
        auto start = Clock::now();
        auto settled=start;
        auto status=residentStatus();
        // Let the service consume completed builds and start any newer queued job.
        do {
            MSG msg;
            while (PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)) DispatchMessageW(&msg);
            auto next=residentStatus();
            if(next!=status) {status=next;settled=Clock::now();}
            if (Clock::now()-start >= std::chrono::seconds(15)) {
                std::printf("Preload stalled: need %u loads, started=%u completed=%u\n",
                    minimumLoads,static_cast<unsigned>(status),static_cast<unsigned>(status>>32));
                require(false,461);
            }
            Sleep(5);
        } while (static_cast<unsigned>(status) < minimumLoads || (status >> 32) != (status & 0xffffffffULL) ||
            Clock::now()-settled<std::chrono::milliseconds(35));
        std::printf("Background preload wait: %.3f ms (started=%u completed=%u)\n",
            std::chrono::duration<double,std::milli>(Clock::now()-start).count(),
            static_cast<unsigned>(status),static_cast<unsigned>(status>>32));
    };
    PROCESS_MEMORY_COUNTERS_EX memory{}; memory.cb = sizeof(memory);
    if (GetProcessMemoryInfo(GetCurrentProcess(),(PROCESS_MEMORY_COUNTERS*)&memory,sizeof(memory)))
        std::printf("Harness memory after TSF activation: private %.1f MiB, working set %.1f MiB\n",memory.PrivateUsage/1048576.0,memory.WorkingSetSize/1048576.0);
    ComPtr<ITfKeyEventSink> keys; require(SUCCEEDED(service.As(&keys)),14);
    if (!visual && !zhuyinOnly) {
        started = Clock::now();
        for (int i=0;i<100;++i) require(SUCCEEDED(keys->OnSetFocus(FALSE)),360);
        std::printf("Idle focus loss (100 calls): %.3f ms\n",std::chrono::duration<double,std::milli>(Clock::now()-started).count());
        BYTE previous[256], keyboard[256]{}; require(GetKeyboardState(previous),361);
        for (int win : {VK_LWIN,VK_RWIN}) {
            keyboard[win]=0x80; require(SetKeyboardState(keyboard),362);
            started = Clock::now();
            for (int i=0;i<100;++i) for (WPARAM key : {WPARAM('R'),WPARAM('E')}) {
                BOOL test=TRUE,eaten=TRUE;
                require(SUCCEEDED(keys->OnTestKeyDown(context.Get(),key,0,&test)) && !test,363);
                require(SUCCEEDED(keys->OnKeyDown(context.Get(),key,0,&eaten)) && !eaten,364);
            }
            std::printf("Win shortcuts (%s, 400 callbacks): %.3f ms\n",win==VK_LWIN?"left":"right",std::chrono::duration<double,std::milli>(Clock::now()-started).count());
            keyboard[win]=0;
        }
        require(SetKeyboardState(previous),365);
    }
    if (cold) {
        // This DLL lives in a fixture without any lexicon or model. Activation,
        // focus loss and shortcuts must succeed even if background loading fails.
        BOOL test=FALSE; require(SUCCEEDED(keys->OnTestKeyDown(context.Get(),'S',0,&test)) && test,366);
        waitPreload();
        BOOL unavailableEaten=FALSE;
        require(SUCCEEDED(keys->OnKeyDown(context.Get(),'S',0,&unavailableEaten)) && unavailableEaten,469);
        require(store->text.empty(),470); // Failed core retains input for bounded recovery.
        BOOL eaten=FALSE; require(SUCCEEDED(keys->OnKeyDown(context.Get(),'S',0,&eaten)) && eaten,462);
        require((residentStatus() & 0xffffffffULL)<=2,463); // Following keys join the retained queue.
        require(SUCCEEDED(service->Deactivate()),367); keys.Reset(); service.Reset();
        thread->SetFocus(nullptr); document->Pop(TF_POPF_ALL); context.Reset(); document.Reset();
        store.Reset(); proxy.Reset(); identifiers.Reset(); thread->Deactivate(); thread.Reset(); factory.Reset();
        auto unload = (HRESULT (WINAPI*)())GetProcAddress(dll,"DllCanUnloadNow"); require(unload && unload()==S_FALSE && liveObjects()==0,368);
        FreeLibrary(dll); CoUninitialize(); std::puts("PASS: activation and system shortcuts require no model or lexicon"); return 0;
    }
    auto press = [&](WPARAM vk, int check) {
        if(!visual) { BYTE keyboard[256]{}; keyboard[VK_NUMLOCK]=1; require(SetKeyboardState(keyboard),1045); }
        BOOL test = FALSE, eaten = FALSE;
        HRESULT hr=keys->OnTestKeyDown(context.Get(),vk,0,&test);
        if(FAILED(hr)||!test)std::printf("OnTestKeyDown: vk=%llu hr=%08lx accepted=%d layout=%p\n",(unsigned long long)vk,(unsigned long)hr,test,GetKeyboardLayout(0));
        require(SUCCEEDED(hr) && test,check);
        hr=keys->OnKeyDown(context.Get(),vk,0,&eaten);
        if(FAILED(hr)||!eaten)std::printf("OnKeyDown: vk=%llu hr=%08lx eaten=%d\n",(unsigned long long)vk,(unsigned long)hr,eaten);
        require(SUCCEEDED(hr) && eaten,check+1);
    };
    ComPtr<ITfUIElementMgr> ui;
    ComPtr<IEnumTfUIElements> elements;
    ComPtr<ITfUIElement> element;
    ComPtr<ITfCandidateListUIElement> candidates;
    if (zhuyinOnly) {
        wchar_t isolated[8]{}, local[MAX_PATH]{};
        require(GetEnvironmentVariableW(L"SHANJIE_TEST_PROFILE",isolated,8) && std::wstring(isolated)==L"1",1200);
        require(GetEnvironmentVariableW(L"LOCALAPPDATA",local,MAX_PATH),1201);
        auto profile=std::wstring(local)+L"/Featherkey/profile.ini";
        require(WritePrivateProfileStringW(L"candidates",L"space_operates",L"1",profile.c_str()),1202);
        require(WritePrivateProfileStringW(L"candidates",L"up_cycles",L"1",profile.c_str()),1203);
        require(WritePrivateProfileStringW(L"input",L"space_commits",L"1",profile.c_str()),1204);
        require(WritePrivateProfileStringW(L"engine",L"prediction",L"1",profile.c_str()),1205);
        for (auto interaction : {L"windows",L"shanjie"}) {
            require(WritePrivateProfileStringW(L"profile",L"interaction",interaction,profile.c_str()),1206);
            require(WritePrivateProfileStringW(L"input",L"keyboard",L"1",profile.c_str()),1207);
            require(WritePrivateProfileStringW(L"input",L"zhuyin_only",L"1",profile.c_str()),1208);
            localNotify(L"Shanjie.ProfileChanged.v2");
            waitPreload();
            auto prefix=store->text;
            for (wchar_t key : std::wstring(L"SU3")) press(key,1210);
            press(VK_SPACE,1212);
            for (wchar_t key : std::wstring(L"CL3")) press(key,1214);
            require(store->text==prefix+L"ㄋㄧˇ ㄏㄠˇ",1216);
            press(VK_UP,1217); press(VK_DOWN,1219);
            require(store->text==prefix+L"ㄋㄧˇ ㄏㄠˇ",1221);
            // The previous mode stays editable until the user submits and the new engine takes over.
            require(WritePrivateProfileStringW(L"input",L"zhuyin_only",L"0",profile.c_str()),1222);
            localNotify(L"Shanjie.ProfileChanged.v2");
            waitPreload();
            require(store->text==prefix+L"ㄋㄧˇ ㄏㄠˇ",1223);
            press(VK_BACK,1242); require(store->text==prefix+L"ㄋㄧˇ ㄏㄠ",1244);
            press('3',1246); press(VK_RETURN,1248);
            prefix+=L"ㄋㄧˇ ㄏㄠˇ";
            require(store->text==prefix,1250);
            waitPreload();
            for (wchar_t key : std::wstring(L"SU3")) press(key,1224);
            require(store->text==prefix+L"你",1226); press(VK_RETURN,1227);
            require(WritePrivateProfileStringW(L"input",L"keyboard",L"2",profile.c_str()),1229);
            require(WritePrivateProfileStringW(L"input",L"zhuyin_only",L"1",profile.c_str()),1230);
            auto queued=residentStatus();
            localNotify(L"Shanjie.ProfileChanged.v2");
            // Wait for the worker without pumping messages, so the poll timer cannot adopt
            // the build: the next key itself must switch to the new layout.
            for (auto start=Clock::now();;Sleep(5)) {
                auto now=residentStatus();
                if ((now & 0xffffffffULL) != (queued & 0xffffffffULL) && (now >> 32) == (now & 0xffffffffULL)) break;
                require(Clock::now()-start < std::chrono::seconds(15),1252);
            }
            prefix+=L"你";
            for (wchar_t key : std::wstring(L"NE3HZ3")) press(key,1231);
            require(store->text==prefix+L"ㄋㄧˇㄏㄠˇ",1233);
            press(VK_BACK,1234); require(store->text==prefix+L"ㄋㄧˇㄏㄠ",1236);
            press('3',1237); press(VK_RETURN,1239);
            require(store->text==prefix+L"ㄋㄧˇㄏㄠˇ",1241);
        }
        std::puts("PASS: pure Zhuyin, literal Space, both layouts, both interactions and mode reload");
    } else {
    // Release a service while its background job may still be running; the next
    // service must acquire that job, not launch a second model load.
    require(SUCCEEDED(service->Deactivate()),464); keys.Reset(); service.Reset();
    require(SUCCEEDED(factory->CreateInstance(nullptr,IID_PPV_ARGS(&service))),465);
    require(SUCCEEDED(service->ActivateEx(proxy.Get(),serviceClient,TF_TMAE_UIELEMENTENABLEDONLY)),466);
    require(SUCCEEDED(service.As(&keys)),467);
    waitPreload();
    require((residentStatus() & 0xffffffffULL)==1,468);
    if (GetProcessMemoryInfo(GetCurrentProcess(),(PROCESS_MEMORY_COUNTERS*)&memory,sizeof(memory)))
        std::printf("Harness memory with resident core: private %.1f MiB, working set %.1f MiB\n",memory.PrivateUsage/1048576.0,memory.WorkingSetSize/1048576.0);
    started = Clock::now();
    for (wchar_t key : std::wstring(L"SU3CL3")) press(key,20);
    std::printf("First composition (6 keys): %.3f ms\n",std::chrono::duration<double,std::milli>(Clock::now()-started).count());
    if(store->text!=L"你好") std::wprintf(L"First composition actual: %ls\n",store->text.c_str());
    require(store->text == L"你好",30); require(store->selection.acpStart == 2 && store->selection.acpEnd == 2,31);
    if (!original && !visual) {
        press(VK_HOME,120); press(VK_RIGHT,122); press(VK_DOWN,124);
        require(store->selection.acpStart == 1 && store->selection.acpEnd == 1,126);
        press(VK_ESCAPE,127); press(VK_END,129);
        store->externalCaret(0);
        MSG pending{}; while (PeekMessageW(&pending,nullptr,0,0,PM_REMOVE)) { TranslateMessage(&pending); DispatchMessageW(&pending); }
        press(VK_DOWN,132); require(store->selection.acpStart == 0,134);
        press(VK_ESCAPE,135); press(VK_END,137);
    }
    press(VK_RETURN,32); require(store->text == L"你好",34);
    auto residentLoads = residentStatus() & 0xffffffffULL;
    require(SUCCEEDED(service->Deactivate()),469); keys.Reset(); service.Reset();
    require(SUCCEEDED(factory->CreateInstance(nullptr,IID_PPV_ARGS(&service))),470);
    started = Clock::now();
    require(SUCCEEDED(service->ActivateEx(proxy.Get(),serviceClient,TF_TMAE_UIELEMENTENABLEDONLY)),471);
    require(SUCCEEDED(service.As(&keys)),472);
    press('S',473); press(VK_ESCAPE,475);
    std::printf("Resident reactivation + first key/cancel: %.3f ms\n",std::chrono::duration<double,std::milli>(Clock::now()-started).count());
    require((residentStatus() & 0xffffffffULL)==residentLoads && store->text==L"你好",477);
    press('S',35); press(VK_ESCAPE,37); require(store->text == L"你好",39);
    press('S',40); press('U',42); press('3',44); press(VK_DOWN,46);
    require(SUCCEEDED(thread.As(&ui)),48);
    require(SUCCEEDED(ui->EnumUIElements(&elements)),49);
    ULONG fetched = 0; require(elements->Next(1,&element,&fetched) == S_OK && fetched,50);
    require(SUCCEEDED(element.As(&candidates)),51);
    UINT count = 0;
    require(SUCCEEDED(candidates->GetCount(&count)) && count > 0 && count <= 10u,52);
    if (!visual && !original) {
        press(VK_DOWN,70); UINT selection = 0; candidates->GetSelection(&selection); require(selection == 1,72);
        press(VK_RETURN,73); require(store->text == L"你好妳",75);
        ComPtr<IEnumTfUIElements> afterEnter; ui->EnumUIElements(&afterEnter);
        ComPtr<ITfUIElement> remaining; ULONG remainingCount = 0;
        require(afterEnter->Next(1,&remaining,&remainingCount) == S_FALSE && !remainingCount,76);
        BOOL enterAgain = TRUE; keys->OnTestKeyDown(context.Get(),VK_RETURN,0,&enterAgain); require(!enterAgain,77);
        press('S',78); press('U',80); press('3',82); press(VK_DOWN,84); press('2',86);
        require(store->text == L"你好妳妳",88); press(VK_RETURN,89);
        press(VK_SHIFT,91); BOOL eaten = FALSE;
        require(SUCCEEDED(keys->OnKeyUp(context.Get(),VK_SHIFT,0,&eaten)) && eaten,93);
        BOOL test = TRUE; keys->OnTestKeyDown(context.Get(),'S',0,&test); require(!test,94);
        press(VK_SHIFT,95); require(SUCCEEDED(keys->OnKeyUp(context.Get(),VK_SHIFT,0,&eaten)) && eaten,97);
        press('S',98); press(VK_ESCAPE,100);
        press(VK_LSHIFT,140); require(SUCCEEDED(keys->OnKeyUp(context.Get(),VK_LSHIFT,0,&eaten)) && eaten,142);
        keys->OnTestKeyDown(context.Get(),'S',0,&test); require(!test,143);
        press(VK_RSHIFT,144); require(SUCCEEDED(keys->OnKeyUp(context.Get(),VK_RSHIFT,0,&eaten)) && eaten,146);
        keys->OnTestKeyDown(context.Get(),'S',0,&test); require(test,147);
        auto noCandidates = [&] {
            ComPtr<IEnumTfUIElements> active; ui->EnumUIElements(&active);
            ComPtr<ITfUIElement> item; ULONG found = 0;
            return active->Next(1,&item,&found) == S_FALSE && !found;
        };
        auto beforeSpaces = store->text;
        auto spaceCaret = store->selection.acpStart;
        press('S',480); press('U',482); press('3',484); press(VK_SPACE,486); press(VK_SPACE,488);
        auto withSpaces = beforeSpaces; withSpaces.insert(spaceCaret,L"你  ");
        require(store->text == withSpaces && noCandidates(),490);
        press(VK_BACK,491); press(VK_ESCAPE,493);
        require(store->text == beforeSpaces,495); // Spaces and text were still one editable composition.
        press('S',496); press('U',498); press('3',500); press(VK_DOWN,502);
        auto candidateSpace = store->text; candidateSpace.insert(store->selection.acpStart,L" ");
        press(VK_SPACE,504);
        require(store->text == candidateSpace && noCandidates(),506);
        press(VK_ESCAPE,507); require(store->text == beforeSpaces,509);
        wchar_t local[32768]; GetEnvironmentVariableW(L"LOCALAPPDATA",local,32768);
        auto profile = std::wstring(local) + L"/Featherkey/profile.ini";
        {
            // Keypad literals: compose with pending text, while 1–9 still select an open list.
            BOOL idle = FALSE; require(SUCCEEDED(keys->OnTestKeyDown(context.Get(),VK_NUMPAD1,0,&idle)) && idle,900);
            auto beforeKeypad = store->text; auto keypadCaret = store->selection.acpStart;
            press('S',901); press('U',903); press('3',905); press(VK_NUMPAD1,907);
            beforeKeypad.insert(keypadCaret,L"你1");
            require(store->text == beforeKeypad && noCandidates(),909);
            press(VK_DIVIDE,970); beforeKeypad.insert(store->selection.acpStart - 1,L"/");
            require(store->text == beforeKeypad,972);
            press(VK_ESCAPE,973); // Literal insertion kept the whole composition editable.
            press('S',975); press('U',977); press('3',979); press(VK_NUMPAD1,981); press(VK_RETURN,983);
            auto beforePick = store->text;
            press('S',910); press('U',912); press('3',914); press(VK_DOWN,916); require(!noCandidates(),918);
            press(VK_NUMPAD1,919);
            require(noCandidates() && store->text.size() == beforePick.size() + 1 && store->text.find(L'1',store->selection.acpStart - 1) == std::wstring::npos,921);
            std::puts("Keypad literals: editable composition, operators and candidate selection passed");

            // Right arrow: steps by default, turns the page with right_pages, and stops at the end without wrap_pages.
            // The list holds only the current page, so the page shows in its first candidate.
            auto top = [&] { BSTR value = nullptr; require(SUCCEEDED(candidates->GetString(0,&value)) && value,922); std::wstring text(value); SysFreeString(value); return text; };
            auto selected = [&] { UINT value = 0; require(SUCCEEDED(candidates->GetSelection(&value)),923); return value; };
            press('S',924); press('U',926); press('3',928); press(VK_DOWN,930);
            auto firstPage = top();
            press(VK_RIGHT,932); require(top() == firstPage && selected() == 1,934);
            press(VK_ESCAPE,935); press(VK_ESCAPE,937);
            require(WritePrivateProfileStringW(L"candidates",L"right_action",L"page",profile.c_str()),939);
            require(WritePrivateProfileStringW(L"candidates",L"wrap_pages",L"0",profile.c_str()),940);
            localNotify(L"Shanjie.ProfileChanged.v2");
            press('S',941); press('U',943); press('3',945); press(VK_DOWN,947);
            require(top() == firstPage,948);
            press(VK_RIGHT,949); auto secondPage = top(); require(secondPage != firstPage,951);
            auto beforeDown = selected(); press(VK_DOWN,952); require(top() == secondPage && selected() == beforeDown + 1,954);
            std::wstring last; 
            for (int i = 0; i < 200; ++i) { press(VK_RIGHT,955); last = top(); require(last != firstPage,957); }
            press(VK_RIGHT,958); require(top() == last,960);
            press(VK_ESCAPE,961); press(VK_ESCAPE,962);
            require(WritePrivateProfileStringW(L"candidates",L"right_action",L"none",profile.c_str()),963);
            require(WritePrivateProfileStringW(L"candidates",L"wrap_pages",L"1",profile.c_str()),964);
            localNotify(L"Shanjie.ProfileChanged.v2");
            std::puts("Right arrow: steps by default, turns pages when enabled, stops at the end without wrap passed");
            require(WritePrivateProfileStringW(L"candidates",L"right_action",L"expand",profile.c_str()),985);
            localNotify(L"Shanjie.ProfileChanged.v2");
            auto beforeGrid=store->text; auto gridCaret=store->selection.acpStart;
            press('G',986);press('4',988);press(VK_DOWN,990);press(VK_RIGHT,992);
            UINT gridCount=0;candidates->GetCount(&gridCount);require(gridCount>10&&gridCount<=50,994);
            press(VK_DOWN,995);require(selected()==1,997);
            press(VK_TAB,998);require(selected()==11,1000);
            press(VK_DOWN,1001);require(selected()==12,1003);
            press(VK_UP,1004);require(selected()==11,1006);
            press(VK_LEFT,1007);require(selected()==1,1008);
            press(VK_UP,1007);require(selected()==0,1008);
            press(VK_UP,1007);candidates->GetCount(&gridCount);require(gridCount<=10,1009);
            // Tab shares the action with the right arrow in the Windows interaction.
            press(VK_TAB,1023);candidates->GetCount(&gridCount);require(gridCount>10&&gridCount<=50,1025);
            press(VK_UP,1026);candidates->GetCount(&gridCount);require(gridCount<=10,1027);
            press(VK_RIGHT,1010);candidates->GetCount(&gridCount);require(gridCount>10&&gridCount<=50,1012);
            press(VK_RIGHT,1013);
            require(selected()==10,1015);
            BSTR gridWord=nullptr;require(SUCCEEDED(candidates->GetString(10,&gridWord)),1016);
            std::wstring chosen(gridWord);SysFreeString(gridWord);
            press('1',1017);beforeGrid.insert(gridCaret,chosen);require(store->text==beforeGrid,1019);
            press(VK_RETURN,1020);
            require(WritePrivateProfileStringW(L"candidates",L"right_action",L"none",profile.c_str()),1022);
            localNotify(L"Shanjie.ProfileChanged.v2");
            std::puts("Right arrow expand: same-column navigation, top-row collapse and numeric selection passed");
        }
        require(WritePrivateProfileStringW(L"input",L"space_commits",L"1",profile.c_str()),510);
        require(WritePrivateProfileStringW(L"candidates",L"space_operates",L"1",profile.c_str()),511);
        localNotify(L"Shanjie.ProfileChanged.v2");
        localNotify(L"Shanjie.ProfileChanged.v1"); // A legacy sender is safe: the receiver only reads.
        press('S',180); press('U',182); press(VK_SPACE,184);
        require(noCandidates(),186); // First-tone space completes reading without opening a list.
        press(VK_ESCAPE,187);
        press('S',150); press('U',152); press('3',154);
        BOOL passed = TRUE;
        require(SUCCEEDED(keys->OnKeyDown(context.Get(),VK_SPACE,0,&passed)) && passed && !store->text.empty() && store->text.back() != L' ',156);
        require(noCandidates(),157); // Space commits under Down; no unsolicited association.
        require(WritePrivateProfileStringW(L"candidates",L"open",L"space",profile.c_str()),158);
        press('S',370); press('U',372); press('3',374); press(VK_SPACE,376);
        require(noCandidates(),378); // Direct INI edits have no per-key polling.
        localNotify(L"Shanjie.ProfileChanged.v2");
        press('S',159); press('U',161); press('3',163); press(VK_SPACE,165);
        require(!noCandidates(),167); // The same service sees the saved trigger without reactivation.
        press(VK_ESCAPE,168);
        require(WritePrivateProfileStringW(L"candidates",L"open",L"down",profile.c_str()),170);
        localNotify(L"Shanjie.ProfileChanged.v2");
        press(VK_DOWN,171); require(!noCandidates(),173);
        ComPtr<ITfThreadFocusSink> focus; require(SUCCEEDED(service.As(&focus)),174);
        std::wstring folder = std::wstring(local) + L"\\Featherkey";
        CharUpperBuffW(folder.data(),(DWORD)folder.size()); std::replace(folder.begin(),folder.end(),L'\\',L'_');
        auto mutexName = L"Local\\ShanjieLearning-" + folder;
        HANDLE ready = CreateEventW(nullptr,TRUE,FALSE,nullptr), release = CreateEventW(nullptr,TRUE,FALSE,nullptr);
        require(ready && release,393);
        std::thread writer([&] {
            HANDLE mutex = CreateMutexW(nullptr,FALSE,mutexName.c_str());
            require(mutex && GetLastError()==ERROR_ALREADY_EXISTS,395);
            require(mutex && WaitForSingleObject(mutex,INFINITE)==WAIT_OBJECT_0,394);
            SetEvent(ready); WaitForSingleObject(release,INFINITE); ReleaseMutex(mutex); CloseHandle(mutex);
        });
        WaitForSingleObject(ready,INFINITE); auto beforeFocus = store->text; started = Clock::now();
        HRESULT lostFocus = focus->OnKillThreadFocus();
        double focusMs = std::chrono::duration<double,std::milli>(Clock::now()-started).count();
        SetEvent(release); writer.join(); CloseHandle(ready); CloseHandle(release);
        std::printf("Focus commit while learning writer holds mutex: %.3f ms\n",focusMs);
        require(SUCCEEDED(lostFocus) && noCandidates() && store->text==beforeFocus && focusMs<200,175);
        press('S',190); press('U',192); press('3',194);
        auto beforeReload = store->text;
        require(WritePrivateProfileStringW(L"engine",L"ranking",L"formal",profile.c_str()),196);
        localNotify(L"Shanjie.ProfileChanged.v2");
        require(store->text == beforeReload && noCandidates(),197); // Engine replacement keeps pending text.
        require(WritePrivateProfileStringW(L"engine",L"rerank_level",L"aggressive",profile.c_str()),198);
        localNotify(L"Shanjie.ProfileChanged.v2");
        press('S',200); press('U',202); press('3',204); press(VK_DOWN,206); press(VK_RETURN,208);
        require(noCandidates(),210);
        require(WritePrivateProfileStringW(L"engine",L"rerank_level",L"standard",profile.c_str()),211);
        localNotify(L"Shanjie.ProfileChanged.v2");
        press('G',212); press('4',214); press(VK_DOWN,216); press(VK_RIGHT,218);
        UINT tableCount = 0; candidates->GetCount(&tableCount); require(tableCount > 0 && tableCount <= 10,220);
        press(VK_UP,221); UINT afterUp = 0; candidates->GetCount(&afterUp); require(afterUp == tableCount,223);
        press(VK_ESCAPE,224); press(VK_RETURN,226);
        press('S',244); press('U',246); press('3',248); press(VK_DOWN,250); press('1',252);
        require(noCandidates(),254); // Windows defaults do not prompt associated phrases.
        press(VK_RETURN,258);
        require(WritePrivateProfileStringW(L"input",L"associations",L"1",profile.c_str()),260);
        localNotify(L"Shanjie.ProfileChanged.v2");
        press('S',262); press('U',264); press('3',266); press(VK_DOWN,268); press('1',270);
        require(!noCandidates(),272);
        require(WritePrivateProfileStringW(L"input",L"associations",L"0",profile.c_str()),228);
        localNotify(L"Shanjie.ProfileChanged.v2");
        require(noCandidates(),255); press(VK_RETURN,256);
        press('S',230); press('U',232); press('3',234); press(VK_DOWN,236); press('1',238);
        require(noCandidates(),240); press(VK_RETURN,241);
        for (const auto* pack : {L"0",L"1"}) { // Each value rebuilds the engine.
            require(WritePrivateProfileStringW(L"engine",L"it_pack",pack,profile.c_str()),280);
            localNotify(L"Shanjie.ProfileChanged.v2");
            press('S',282); require(noCandidates(),284);
            require(WritePrivateProfileStringW(L"engine",L"prediction",L"1",profile.c_str()),285);
            localNotify(L"Shanjie.ProfileChanged.v2");
            require(!noCandidates(),286); press(VK_TAB,287);
            require(WritePrivateProfileStringW(L"engine",L"prediction",L"0",profile.c_str()),289);
            localNotify(L"Shanjie.ProfileChanged.v2");
            require(noCandidates(),290); press(VK_ESCAPE,291);
            press('S',293); press('U',295); press('3',297); press(VK_DOWN,299); press(VK_RETURN,301);
            require(noCandidates(),303);
        }
        require(WritePrivateProfileStringW(L"candidates",L"enter_commits",L"0",profile.c_str()),310);
        localNotify(L"Shanjie.ProfileChanged.v2");
        press('S',311); press('U',313); press('3',315); press(VK_DOWN,317); press(VK_RETURN,319);
        BOOL enterReady = FALSE; keys->OnTestKeyDown(context.Get(),VK_RETURN,0,&enterReady); require(enterReady,321);
        press(VK_RETURN,322);
        require(WritePrivateProfileStringW(L"input",L"space_after_commit",L"0",profile.c_str()),324);
        localNotify(L"Shanjie.ProfileChanged.v2");
        press('S',325); press('U',327); press('3',329); press(VK_SPACE,331); require(noCandidates(),333);
        require(WritePrivateProfileStringW(L"input",L"keyboard",L"3",profile.c_str()),334);
        localNotify(L"Shanjie.ProfileChanged.v2");
        waitPreload();
        press('Z',335); press('H',337); press('U',339); auto beforePinyinReload = store->text;
        require(WritePrivateProfileStringW(L"engine",L"rerank_level",L"conservative",profile.c_str()),341);
        localNotify(L"Shanjie.ProfileChanged.v2");
        require(store->text == beforePinyinReload && noCandidates(),342);
        require(WritePrivateProfileStringW(L"input",L"keyboard",L"1",profile.c_str()),380);
        const auto restartLoad = static_cast<unsigned>(residentStatus())+1;
        localNotify(L"Shanjie.Restart.v2");
        require(store->text == beforePinyinReload && noCandidates(),381);
        waitPreload(restartLoad);
        press('S',382); press('U',384); press('3',386); press(VK_DOWN,388); press(VK_RETURN,390);
        require(noCandidates(),392); // Explicit restart reloads the directly edited keyboard and preserves pending pinyin.
        press(VK_RETURN,391); // With Enter-to-select, the second Enter submits the composition.
        const auto mixedLoad = static_cast<unsigned>(residentStatus())+1;
        require(WritePrivateProfileStringW(L"input",L"mixed_input",L"1",profile.c_str()),400);
        require(WritePrivateProfileStringW(L"input",L"space_commits",L"0",profile.c_str()),512);
        require(WritePrivateProfileStringW(L"candidates",L"space_operates",L"0",profile.c_str()),513);
        localNotify(L"Shanjie.ProfileChanged.v2");
        waitPreload(mixedLoad);
        for (int spaces : {0,1,2}) {
            for (wchar_t key : std::wstring(L"SU3CL35K4G4")) press(key,514);
            auto beforeEnglish = store->text; auto englishCaret = store->selection.acpStart;
            for (wchar_t key : std::wstring(L"ENGLISH")) press(key,516);
            for (int i=0;i<spaces;++i) press(VK_SPACE,518);
            auto expected = beforeEnglish; expected.insert(englishCaret,L"english"+std::wstring(spaces,L' '));
            if(store->text!=expected)std::wprintf(L"Mixed English mismatch: actual [%ls] expected [%ls]\n",store->text.c_str(),expected.c_str());
            require(store->text == expected,520);
            press('5',521); press('J',523); press(VK_OEM_2,525); press(VK_SPACE,527); press('J',529); press('P',531); press('6',533);
            expected.insert(englishCaret+7+spaces,L"中文");
            require(store->text == expected,535);
            press(VK_RETURN,536); require(store->text == expected,538);
        }
        std::puts("Mixed English/Chinese: literal english retained with zero/one/two spaces; spaces remain editable; legacy switches passed");
        auto beforeSmart = store->text;
        auto smartCaret = store->selection.acpStart;
        press('C',402); press('A',404); press('L',406); press('L',408);
        press('S',410); press('U',412); press('3',414); press(VK_RETURN,416);
        beforeSmart.insert(smartCaret,L"call你");
        require(store->text == beforeSmart,418);
        auto beforeRaw = store->text; auto rawCaret = store->selection.acpStart;
        press('G',420); press('J',422);
        beforeRaw.insert(rawCaret,L"gj"); require(store->text == beforeRaw && !noCandidates(),428);
        press(VK_RETURN,434); require(store->text == beforeRaw,435);
        require(noCandidates(),436);
        press('H',438); press('E',440); press('L',442); press('L',444); press('O',446);
        auto beforeSmartOff = store->text;
        require(WritePrivateProfileStringW(L"input",L"mixed_input",L"0",profile.c_str()),448);
        localNotify(L"Shanjie.ProfileChanged.v2");
        require(store->text == beforeSmartOff && noCandidates(),450);
        press(VK_RETURN,451); require(store->text == beforeSmartOff,453);
        waitPreload();
        press('S',452); require(noCandidates(),454); press(VK_ESCAPE,456);
        std::puts("Mixed input: raw English with reading hint, tone composition, live off preserves English passed");
    }
    if (original) {
        press(VK_RIGHT,110); UINT selection = 0; candidates->GetSelection(&selection); require(selection == 1,112);
        press(VK_ESCAPE,113); press(VK_ESCAPE,115);
        // Tab as upstream (core tests/engine.rs, rule 8 then 21): the list closes, the composition is sent and the App gets the key.
        auto beforeTab=store->text; press('S',1046); press('U',1047); press('3',1048); press(VK_DOWN,1049);
        BOOL tabTest=FALSE, tabEaten=TRUE;
        require(SUCCEEDED(keys->OnTestKeyDown(context.Get(),VK_TAB,0,&tabTest)) && tabTest,1050);
        require(SUCCEEDED(keys->OnKeyDown(context.Get(),VK_TAB,0,&tabEaten)) && !tabEaten,1051);
        require(store->text.size()==beforeTab.size()+1 && store->text.find(L'你')!=std::wstring::npos,1052);
        wchar_t local[32768];GetEnvironmentVariableW(L"LOCALAPPDATA",local,32768);
        auto profile=std::wstring(local)+L"/Featherkey/profile.ini";
        for(auto action:{L"none",L"page",L"expand"}) {
            require(WritePrivateProfileStringW(L"candidates",L"right_action",action,profile.c_str()),1024);
            localNotify(L"Shanjie.ProfileChanged.v2");
            press('G',1025);press('4',1027);press(VK_DOWN,1029);
            BSTR first=nullptr;require(SUCCEEDED(candidates->GetString(0,&first)),1031);
            std::wstring before(first);SysFreeString(first);
            press(VK_RIGHT,1032);UINT rightCount=0;candidates->GetCount(&rightCount);
            if(std::wstring(action)==L"expand") {
                require(rightCount>10&&rightCount<=50,1034);press(VK_DOWN,1035);candidates->GetSelection(&selection);require(selection==5,1037);
            } else if(std::wstring(action)==L"page") {
                BSTR next=nullptr;require(SUCCEEDED(candidates->GetString(0,&next)),1038);
                require(std::wstring(next)!=before,1039);SysFreeString(next);
            } else {candidates->GetSelection(&selection);require(selection==1&&rightCount<=10,1040);}
            press(VK_ESCAPE,1041);press(VK_ESCAPE,1043);
        }
        // The template turns the single-Shift switch on as upstream does; turned off, Shift passes through untouched.
        require(WritePrivateProfileStringW(L"shortcuts",L"shift_toggle",L"0",profile.c_str()),116);
        localNotify(L"Shanjie.ProfileChanged.v2");
        BOOL test = TRUE; keys->OnTestKeyDown(context.Get(),VK_SHIFT,0,&test); require(!test,117);
        std::puts("Original Shanjie profile: none/page/expand candidate navigation and unchanged Shift passed");
    }
    if (!visual && !original) {
        wchar_t local[32768]; GetEnvironmentVariableW(L"LOCALAPPDATA",local,32768);
        auto profile=std::wstring(local)+L"/Featherkey/profile.ini";
        // The baseline commits must not teach a competing word to later cases.
        require(WritePrivateProfileStringW(L"input",L"learning",L"0",profile.c_str()),1116);
        localNotify(L"Shanjie.ProfileChanged.v2");
        waitPreload();
        // Previous lines and NUL-delimited text must not supply recurrence.
        std::wstring baseline;
        for (const auto& prefix : {std::wstring(),std::wstring(L"反映\n"),std::wstring(L"反映\u2028"),std::wstring(L"反映\0",3)}) {
            store->externalText(prefix);
            press('Z',1118);press('0',1120);press('3',1122);
            press('U',1124);press(VK_OEM_2,1126);press('4',1128);
            press(VK_RETURN,1130);
            if(prefix.empty()) {
                baseline=store->text;
                require(baseline==L"反應",1132);
            } else {require(store->text==prefix+baseline,1133);}
        }
        // The useful pair is farther than eight UTF-16 units from the caret.
        // Supplementary characters also exercise the 64-character boundary.
        for (bool supplementary : {false,true}) {
            std::wstring prefix=L"反映";
            for(int i=0;i<40;++i)prefix+=supplementary?L"\U0001F600":L"甲";
            prefix+=L" ";
            store->externalText(prefix);
            press('Z',1100);press('0',1102);press('3',1104);
            press('U',1106);press(VK_OEM_2,1108);press('4',1110);
            press(VK_RETURN,1112);
            require(store->text==prefix+L"反映",1114);
        }
        std::puts("TSF context recurrence: current-line boundaries, long and supplementary-character prefixes passed");
        require(WritePrivateProfileStringW(L"input",L"mixed_input",L"0",profile.c_str()),1260);
        require(WritePrivateProfileStringW(L"input",L"upstream_english",L"1",profile.c_str()),1261);
        for (const auto* overwrite : {static_cast<const wchar_t*>(nullptr), L"1", L"0"}) {
            require(WritePrivateProfileStringW(L"input",L"english_overwrite",overwrite,profile.c_str()),1262);
            localNotify(L"Shanjie.ProfileChanged.v2");
            waitPreload();
            store->externalText(L"");
            press('O',1263); press('K',1264); // Two keys in the same Zhuyin column.
            auto enabled=overwrite && *overwrite==L'1';
            if(store->text!=(enabled ? L"ok" : L"ㄜ")) {
                std::printf("English overwrite %d, text (UTF-16):",enabled);
                for(auto unit:store->text)std::printf(" %04x",(unsigned)unit);
                std::puts("");
            }
            require(store->text==(enabled ? L"ok" : L"ㄜ"),1265);
            press(VK_RETURN,1266);
        }
        std::puts("English overwrite: missing/off preserves Zhuyin, explicit on produces English");
    }
    if (visual) {
        BOOL shown = TRUE; candidates->IsShown(&shown); require(!shown,61);
        store->layoutReady = true; store->layoutChanged();
        MSG msg{};
        for (unsigned i = 0; i < 50; ++i) {
            while (PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)) { TranslateMessage(&msg); DispatchMessageW(&msg); }
            candidates->IsShown(&shown); if (shown) break;
            Sleep(10);
        }
        require(shown,62);
        std::puts("Deferred TSF layout: native candidate window became visible"); std::fflush(stdout);
        visibleKeys = keys.Get(); visibleContext = context.Get();
        while (GetMessageW(&msg,nullptr,0,0) > 0) { TranslateMessage(&msg); DispatchMessageW(&msg); }
        visibleKeys = nullptr; visibleContext = nullptr;
    }
    }
    service->Deactivate(); keys.Reset(); service.Reset(); candidates.Reset(); element.Reset(); elements.Reset(); ui.Reset();
    thread->SetFocus(nullptr); document->Pop(TF_POPF_ALL); context.Reset(); document.Reset();
    if (store->window) DestroyWindow(store->window); visibleStore = nullptr;
    store.Reset(); proxy.Reset(); identifiers.Reset(); thread->Deactivate(); thread.Reset(); factory.Reset();
    auto unload = (HRESULT (WINAPI*)())GetProcAddress(dll,"DllCanUnloadNow"); require(unload && unload() == S_FALSE && liveObjects()==0,55);
    FreeLibrary(dll); CoUninitialize(); std::puts("TSF composition, caret, commit, cancel, candidates, and COM lifetime passed");
    return 0;
}
