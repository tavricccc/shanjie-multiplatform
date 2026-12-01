//! Selected-text fallback for TSF bridges. All UIA objects stay on one MTA
//! worker; no clipboard, document range or unbounded text read is used.
use std::{sync::{Arc,atomic::{AtomicBool,Ordering},mpsc},time::{Duration,Instant}};
use windows::{core::*,Win32::{Foundation::*,System::{Com::*,Ole::*,Variant::VT_R8},
    UI::{Accessibility::*,WindowsAndMessaging::*}}};
static BUSY:AtomicBool=AtomicBool::new(false);
pub(crate) enum Event { Ready(String,RECT), Invalid }
pub(crate) struct Lookup {
    pub receiver:mpsc::Receiver<Event>,
    pub deadline:Instant,
    pub delivered:bool,
    cancel:Arc<AtomicBool>,
}
impl Drop for Lookup { fn drop(&mut self) { self.cancel.store(true,Ordering::Release); } }
struct Busy;
impl Drop for Busy { fn drop(&mut self) { BUSY.store(false,Ordering::Release); } }
struct Apartment;
impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
struct Array(*mut SAFEARRAY);
impl Drop for Array { fn drop(&mut self) { unsafe { let _=SafeArrayDestroy(self.0); } } }
pub(crate) fn checked_word(text:&[u16])->Result<String> {
    if text.len()>=65 { return Err(E_INVALIDARG.into()); }
    let word=String::from_utf16(text).map_err(|_|Error::from_hresult(E_INVALIDARG))?;
    crate::word_store::validate_word(&word).map_err(|_|Error::from_hresult(E_INVALIDARG))?;
    Ok(word)
}
pub(crate) unsafe fn rectangle(selected:&IUIAutomationTextRange)->Result<RECT> {
    let array=Array(selected.GetBoundingRectangles()?);
    if array.0.is_null() || SafeArrayGetDim(array.0)!=1 || SafeArrayGetVartype(array.0)?!=VT_R8 { return Err(E_FAIL.into()); }
    let size=(SafeArrayGetUBound(array.0,1)?-SafeArrayGetLBound(array.0,1)?+1) as usize;
    if size<4 || size>512 || size%4!=0 { return Err(E_FAIL.into()); }
    let mut ptr=std::ptr::null_mut(); SafeArrayAccessData(array.0,&mut ptr)?;
    let values=std::slice::from_raw_parts(ptr as *const f64,size);
    let found=values.chunks_exact(4).find(|v|v.iter().all(|x|x.is_finite() && x.abs()<1_000_000.0) && v[2]>0.0 && v[3]>0.0)
        .map(|v|RECT{left:v[0].floor() as i32,top:v[1].floor() as i32,right:(v[0]+v[2]).ceil() as i32,bottom:(v[1]+v[3]).ceil() as i32});
    SafeArrayUnaccessData(array.0)?;
    found.ok_or(E_FAIL.into())
}
pub(crate) unsafe fn selected(pattern:&IUIAutomationTextPattern)->Result<IUIAutomationTextRange> {
    let ranges=pattern.GetSelection()?;
    if ranges.Length()?!=1 { return Err(E_FAIL.into()); }
    ranges.GetElement(0)
}
unsafe fn inspect(element:&IUIAutomationElement)->Result<(IUIAutomationTextPattern,IUIAutomationTextRange,String)> {
    let (pattern,range,word)=inspect_readonly(element)?;
    if bool::try_from(&range.GetAttributeValue(UIA_IsReadOnlyAttributeId)?)? {return Err(E_ACCESSDENIED.into());}
    Ok((pattern,range,word))
}
pub(crate) unsafe fn inspect_readonly(element:&IUIAutomationElement)->Result<(IUIAutomationTextPattern,IUIAutomationTextRange,String)> {
    if element.CurrentIsPassword()?.as_bool() {return Err(E_ACCESSDENIED.into());}
    let pattern:IUIAutomationTextPattern=element.GetCurrentPatternAs(UIA_TextPatternId)?;
    let range=selected(&pattern)?;
    let word=checked_word(&range.GetText(65)?)?;
    Ok((pattern,range,word))
}
unsafe fn same_selection(pattern:&IUIAutomationTextPattern,range:&IUIAutomationTextRange,word:&str)->Result<bool> {
    let current=selected(pattern)?;
    Ok(range.Compare(&current)?.as_bool() && checked_word(&current.GetText(65)?)?==word
        && !bool::try_from(&current.GetAttributeValue(UIA_IsReadOnlyAttributeId)?)?)
}
unsafe fn run(owner:usize,cancel:&AtomicBool,sender:&mpsc::Sender<Event>)->Result<()> {
    CoInitializeEx(None,COINIT_MULTITHREADED).ok()?; let _apartment=Apartment;
    let automation:IUIAutomation=CoCreateInstance(&CUIAutomation8,None,CLSCTX_INPROC_SERVER)?;
    let settings:IUIAutomation2=automation.cast()?;
    settings.SetConnectionTimeout(300)?; settings.SetTransactionTimeout(500)?;
    let element=automation.GetFocusedElement()?;
    if element.CurrentProcessId()? as u32!=std::process::id() || element.CurrentIsPassword()?.as_bool() { return Err(E_ACCESSDENIED.into()); }
    let native=element.CurrentNativeWindowHandle()?;
    if !native.is_invalid() && GetAncestor(native,GA_ROOT)!=GetAncestor(HWND(owner as _),GA_ROOT) { return Err(E_ACCESSDENIED.into()); }
    let (pattern,range,word)=inspect(&element)?;
    let rect=rectangle(&range)?;
    let unchanged=||->Result<bool> {
        let focused=automation.GetFocusedElement()?;
        if !automation.CompareElements(&element,&focused)?.as_bool() || focused.CurrentIsPassword()?.as_bool() { return Ok(false); }
        same_selection(&pattern,&range,&word)
    };
    if cancel.load(Ordering::Acquire) || !unchanged()? { return Err(E_FAIL.into()); }
    sender.send(Event::Ready(word.clone(),rect)).map_err(|_|Error::from_hresult(E_ABORT))?;
    while !cancel.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(120));
        if cancel.load(Ordering::Acquire) { break; }
        if !unchanged()? { return Err(E_ABORT.into()); }
    }
    Ok(())
}
pub(crate) fn start(owner:HWND)->Option<Lookup> {
    if BUSY.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err() { return None; }
    let (sender,receiver)=mpsc::channel(); let cancel=Arc::new(AtomicBool::new(false));
    let stop=cancel.clone(); let owner=owner.0 as usize;
    // Hold the DLL for the entire worker lifetime, including a slow provider.
    let count=crate::tsf::Count::new();
    if std::thread::Builder::new().name("Shanjie selected text".into()).spawn(move|| {
        let _count=count; let _busy=Busy;
        if unsafe {run(owner,&stop,&sender)}.is_err() && !stop.load(Ordering::Acquire) { let _=sender.send(Event::Invalid); }
    }).is_err() { BUSY.store(false,Ordering::Release); return None; }
    Some(Lookup{receiver,deadline:Instant::now()+Duration::from_millis(1500),delivered:false,cancel})
}
#[cfg(test)] mod tests {
    use super::*;
    use std::{os::windows::io::AsRawHandle,process::Command};
    use windows::Win32::System::{LibraryLoader::GetModuleHandleW,Threading::*};

    // These failures mean a provider/RPC endpoint may still be becoming ready.
    // Policy rejections and generic E_FAIL are deliberately never retried.
    unsafe fn provider_call<T>(label:&str,stage:&str,hwnd:HWND,mut call:impl FnMut()->Result<T>)->Result<T> {
        let deadline=Instant::now()+Duration::from_secs(3);
        for attempt in 1..=3 {
            match call() {
                Ok(value)=>return Ok(value),
                Err(error)=>{
                    let code=error.code();
                    let transient=matches!(code.0 as u32,0x80040201|0x80131505|0x80010001|0x8001010A);
                    eprintln!("UIA_FIXTURE {label} stage={stage} attempt={attempt} hresult=0x{:08X} transient={transient}",code.0 as u32);
                    if !transient || attempt==3 || Instant::now()>=deadline {return Err(error);}
                    // Synchronize with the owning STA's message queue before
                    // another provider call; do not guess a readiness Sleep.
                    if SendMessageTimeoutW(hwnd,WM_NULL,WPARAM(0),LPARAM(0),SMTO_ABORTIFHUNG|SMTO_BLOCK,500,None).0==0 {
                        return Err(Error::from_thread());
                    }
                }
            }
        }
        unreachable!()
    }

    #[test] fn only_short_selected_han_is_accepted() {
        for value in ["頭髮","與","漢" ] { assert!(checked_word(&value.encode_utf16().collect::<Vec<_>>()).is_ok()); }
        for value in ["","private text","漢\n字","123","漢 字"] { assert!(checked_word(&value.encode_utf16().collect::<Vec<_>>()).is_err()); }
        assert!(checked_word(&"漢".repeat(33).encode_utf16().collect::<Vec<_>>()).is_err());
        assert!(checked_word(&[0xd800]).is_err());
    }
    #[test] fn real_native_edit_selection_and_protection_on_mta() { unsafe {
        // Core FFI tests install a process-wide quiet panic hook. A dedicated
        // test process also isolates UIA/COM from the rest of the Rust suite and
        // preserves the worker's panic/fixture diagnostics in CI stdout/stderr.
        if std::env::var_os("SHANJIE_UIA_FIXTURE_CHILD").is_none() {
            let mut child=Command::new(std::env::current_exe().unwrap())
                .args(["--exact","selection_text::tests::real_native_edit_selection_and_protection_on_mta","--nocapture"])
                .env("SHANJIE_UIA_FIXTURE_CHILD","1").spawn().unwrap();
            let wait=WaitForSingleObject(HANDLE(child.as_raw_handle()),30_000);
            if wait!=WAIT_OBJECT_0 {
                let _=child.kill();let _=child.wait();
                eprintln!("UIA_FIXTURE child stage=process-wait wait=0x{:08X} timeout_ms=30000",wait.0);
                panic!("owned UIA fixture process did not complete");
            }
            let status=child.wait().unwrap();
            eprintln!("UIA_FIXTURE child stage=process-exit status={status}");
            assert!(status.success(),"owned UIA fixture failed; see UIA_FIXTURE diagnostics");
            return;
        }
        // This fixture is never focused/activated. UIA is addressed ONLY to its
        // owned HWND; no desktop selection or current user's input is inspected.
        use windows::Win32::UI::Controls::EM_SETSEL;
        let initialized=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
        eprintln!("UIA_FIXTURE owner stage=sta-init hresult=0x{:08X}",initialized.0 as u32);
        initialized.ok().unwrap(); let _apartment=Apartment;
        let module=GetModuleHandleW(None).unwrap();
        for (label,style,start,end,expected) in [
            ("selected",0,1,3,Some("回家")),("empty",0,1,1,None),
            ("readonly",ES_READONLY as u32,1,3,None),("password",ES_PASSWORD as u32,1,3,None),
        ] {
            eprintln!("UIA_FIXTURE {label} stage=create-window style=0x{style:08X} arch={}",std::env::consts::ARCH);
            let hwnd=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,w!("EDIT"),w!("前回家後"),
                WS_POPUP|WS_VISIBLE|WINDOW_STYLE(style),-12000,-12000,300,50,None,None,Some(HINSTANCE(module.0)),None).unwrap();
            SendMessageW(hwnd,EM_SETSEL,Some(WPARAM(start)),Some(LPARAM(end)));
            let done=CreateEventW(None,true,false,None).unwrap();
            let done_address=done.0 as usize;
            let address=hwnd.0 as usize; let (send,recv)=mpsc::channel();
            let worker=std::thread::spawn(move|| {
                let mut stage="mta-init";
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||->Result<String> {
                    CoInitializeEx(None,COINIT_MULTITHREADED).ok()?;let _apartment=Apartment;
                    stage="automation-create";
                    let automation:IUIAutomation=CoCreateInstance(&CUIAutomation8,None,CLSCTX_INPROC_SERVER)?;
                    let settings:IUIAutomation2=automation.cast()?;
                    settings.SetConnectionTimeout(300)?;settings.SetTransactionTimeout(500)?;
                    stage="element-from-hwnd";
                    let native=HWND(address as _);
                    let element=provider_call(label,stage,native,||automation.ElementFromHandle(native))?;
                    stage="provider-ready";
                    provider_call(label,stage,native,|| {
                        let password=element.CurrentIsPassword()?.as_bool();
                        assert_eq!(password,label=="password","{label}: password fixture style");
                        if !password {let _:IUIAutomationTextPattern=element.GetCurrentPatternAs(UIA_TextPatternId)?;}
                        Ok(())
                    })?;
                    if label=="readonly"{
                        stage="readonly-helper";
                        let (_,_,word)=provider_call(label,stage,native,||inspect_readonly(&element))?;
                        assert_eq!(word,"回家","readonly provider is accepted by the helper policy");
                    }
                    stage="strict-inspection";
                    let (pattern,range,word)=provider_call(label,stage,native,||inspect(&element))?;
                    stage="unchanged-selection";
                    let unchanged=same_selection(&pattern,&range,&word)?;
                    eprintln!("UIA_FIXTURE {label} stage={stage} hresult=0x00000000 unchanged={unchanged}");
                    assert!(unchanged);
                    stage="set-native-selection";
                    // EM_SETSEL's reply acknowledges the STA has applied the
                    // change. Unfocused EDIT controls need not raise a UIA
                    // selection event, so that event is not a fixture barrier.
                    let sent=SendMessageTimeoutW(native,EM_SETSEL,WPARAM(0),LPARAM(1),SMTO_ABORTIFHUNG|SMTO_BLOCK,1000,None);
                    assert_ne!(sent.0,0,"{label}: native selection message timed out");
                    stage="changed-selection";
                    let changed=!provider_call(label,stage,native,||same_selection(&pattern,&range,&word))?;
                    eprintln!("UIA_FIXTURE {label} stage={stage} hresult=0x00000000 changed={changed}");
                    assert!(changed);
                    Ok(word)
                }));
                let result=match result {
                    Ok(value)=>value.map_err(|error|(stage,format!("HRESULT 0x{:08X}",error.code().0 as u32),Some(error.code()))),
                    Err(panic)=>{
                        let detail=panic.downcast_ref::<String>().cloned()
                            .or_else(||panic.downcast_ref::<&str>().map(|text|text.to_string())).unwrap_or_else(||"non-string panic".into());
                        Err((stage,detail,None))
                    }
                };
                match &result {
                    Ok(_) => eprintln!("UIA_FIXTURE {label} stage={stage} result=ok"),
                    Err((stage,detail,_)) => eprintln!("UIA_FIXTURE {label} stage={stage} result={detail}"),
                }
                // All UIA references and the MTA apartment have been dropped
                // before the owning STA is allowed to destroy its HWND.
                let _=send.send(result);
                let _=SetEvent(HANDLE(done_address as _));
            });
            let until=Instant::now()+Duration::from_secs(8);
            loop {
                let remaining=until.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    eprintln!("UIA_FIXTURE {label} stage=sta-message-pump timeout_ms=8000");
                    // The parent has a separate hard deadline. Do not destroy a
                    // window while a timed-out provider may still be using it.
                    std::process::exit(1);
                }
                let wait=MsgWaitForMultipleObjectsEx(Some(&[done]),remaining.as_millis() as u32,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
                if wait==WAIT_OBJECT_0 {break;}
                assert_eq!(wait.0,WAIT_OBJECT_0.0+1,"{label}: STA message wait {wait:?}");
                let mut message=MSG::default();
                while PeekMessageW(&mut message,None,0,0,PM_REMOVE).as_bool() {let _=TranslateMessage(&message);DispatchMessageW(&message);}
            }
            worker.join().unwrap();CloseHandle(done).unwrap();
            DestroyWindow(hwnd).unwrap();
            let result=recv.recv().unwrap();
            eprintln!("UIA_FIXTURE {label} stage=destroyed result={result:?}");
            if let Some(expected)=expected {assert_eq!(result.as_deref(),Ok(expected),"{label}");}
            else {
                let expected=if label=="empty" {E_INVALIDARG}else{E_ACCESSDENIED};
                assert!(matches!(result,Err(("strict-inspection",_,Some(code))) if code==expected),
                    "{label}: expected strict policy rejection {expected:?}, got {result:?}");
            }
        }
    } }
}
