//! Owned, nonactivating add-word panel. The TSF context retains focus and selection.
use shanjie_core::engine::Layout;
use std::{cell::{Cell,RefCell}, path::PathBuf, rc::Rc, sync::{mpsc,atomic::{AtomicUsize,Ordering}}, time::{Duration,Instant}};
use windows::{core::*, Win32::{Foundation::*, Graphics::Gdi::*,
    UI::{Controls::{DRAWITEMSTRUCT,ODS_SELECTED,ODS_FOCUS},HiDpi::*, WindowsAndMessaging::*}}};
enum Answer {
    Inspected(u64,std::result::Result<crate::word_store::Inspection,String>),
    Saved(std::result::Result<String,String>),
}
#[derive(Clone,Copy,PartialEq)]
struct Colors { background:COLORREF,border:COLORREF,text:COLORREF,accent:COLORREF,selected:COLORREF }
impl Colors {
    fn read(theme:u32,appearance:crate::appearance::Appearance)->Result<Self> {
        let p=crate::candidate::Palette::with(theme,appearance)?;
        let color=|c:windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F|
            COLORREF((c.r*255.0).round() as u32|((c.g*255.0).round() as u32)<<8|((c.b*255.0).round() as u32)<<16);
        Ok(Self{background:color(p.background),border:color(p.border),text:color(p.text),accent:color(p.accent),selected:color(p.selected)})
    }
}
struct Panel {
    window: HWND,
    control: Rc<Control>,
    paint: Rc<Cell<Paint>>,
    owner: HWND,
    standalone: bool,
    dpi:u32,
    reading_control: HWND,
    status: HWND,
    inspection_control:HWND,
    font: HFONT,
    theme:u32,
    appearance:crate::appearance::Appearance,
    colors:Colors,
    background:HBRUSH,
    border:HBRUSH,
    word: String,
    data: PathBuf,
    reading: String,
    layout: Layout,
    replace: bool,
    saving: bool,
    headless: bool,
    revision:u64,
    checked_revision:Option<u64>,
    check_due:Option<Instant>,
    checking:bool,
    save_after_check:bool,
    receiver: mpsc::Receiver<Answer>,
    sender: mpsc::Sender<Answer>,
}
mod button;
const CLOSE: u32=WM_APP+201;
const KEY: u32=WM_APP+202;
pub(crate) const ROUTE_KEY:u32=KEY;
const ACTION: u32=WM_APP+203;
const THEME: u32=WM_APP+204;
const LAYOUT: u32=WM_APP+205;
static NEXT_ID:AtomicUsize=AtomicUsize::new(1);
#[derive(Clone,Copy)]
struct Paint {font:HFONT,background:HBRUSH,border:HBRUSH,colors:Colors}
struct Control {
    window:Cell<HWND>, closing:Cell<bool>, window_reference:Cell<bool>, id:usize, notify:HWND,
    anchor:Cell<RECT>,
    appearance:Cell<crate::appearance::Appearance>,
}
impl Control {
    fn close(&self) {
        if self.closing.replace(true) {return;}
        unsafe {
            if !self.notify.is_invalid() {let _=PostMessageW(Some(self.notify),crate::native::WORD_CLOSED_MESSAGE,WPARAM(self.id),LPARAM(0));}
            let window=self.window.get();
            if !window.is_invalid(){let _=RemovePropW(window,w!("Shanjie.AddWord.Active.v1"));let _=PostMessageW(Some(window),CLOSE,WPARAM(0),LPARAM(0));}
        }
    }
    fn active(&self)->bool { !self.closing.get() && unsafe {IsWindowVisible(self.window.get()).as_bool()} }
}
// Data owns only this command handle. Native callbacks never borrow Data's
// RefCell to mutate the panel, and no Win32 focus operation runs in that borrow.
pub(crate) struct Popup {control:Rc<Control>}
struct WindowState {
    panel:RefCell<Panel>, control:Rc<Control>, paint:Rc<Cell<Paint>>, _count:crate::tsf::Count,
}
impl Popup {
    pub fn active(&self)->bool {self.control.active()}
    pub fn close(&self) {self.control.close();}
    pub fn id(&self)->usize {self.control.id}
    pub fn window(&self)->HWND{self.control.window.get()}
    pub fn anchor(&self,rect:RECT){
        let old=self.control.anchor.get();
        if (old.left,old.top,old.right,old.bottom)==(rect.left,rect.top,rect.right,rect.bottom){return;}
        self.control.anchor.set(rect);
        unsafe{let _=PostMessageW(Some(self.window()),LAYOUT,WPARAM(0),LPARAM(0));}
    }
    pub fn contains(&self,window:HWND)->bool{unsafe{GetAncestor(window,GA_ROOT)==self.control.window.get()}}
    pub fn accepts(vk:usize,ctrl:bool,alt:bool,win:bool)->bool {Panel::accepts(vk,ctrl,alt,win)}
    pub fn key(&self,vk:usize,ch:Option<char>,ctrl:bool) {
        if vk==27 {self.close();return;}
        if !self.active(){return;}
        unsafe {let _=PostMessageW(Some(self.control.window.get()),KEY,WPARAM(vk|((ctrl as usize)<<16)),LPARAM(ch.map_or(0,|c|c as isize+1)));}
    }
    pub fn set_theme(&self,theme:u32)->Result<()> {if self.control.closing.get(){return Ok(());}unsafe{PostMessageW(Some(self.control.window.get()),THEME,WPARAM(theme as usize),LPARAM(0))}}
    pub fn set_appearance(&self,theme:u32,appearance:crate::appearance::Appearance)->Result<()> {
        self.control.appearance.set(appearance);self.set_theme(theme)
    }
    pub unsafe fn open(owner:HWND,anchor:RECT,word:String,data:PathBuf,layout:Layout,theme:u32,notify:HWND,appearance:crate::appearance::Appearance)->Result<Box<Self>> {
        Self::open_with(owner,None,anchor,word,data,layout,theme,notify,appearance,std::env::var_os("SHANJIE_HEADLESS").is_some())
    }
    pub unsafe fn open_helper(helper:HWND,source:HWND,anchor:RECT,word:String,data:PathBuf,layout:Layout,theme:u32,appearance:crate::appearance::Appearance)->Result<Box<Self>>{
        Self::open_with(helper,Some(source),anchor,word,data,layout,theme,HWND::default(),appearance,std::env::var_os("SHANJIE_HEADLESS").is_some())
    }
    unsafe fn open_with(owner:HWND,source:Option<HWND>,anchor:RECT,word:String,data:PathBuf,layout:Layout,theme:u32,notify:HWND,appearance:crate::appearance::Appearance,headless:bool)->Result<Box<Self>> {
        let (sender,receiver)=mpsc::channel(); let colors=Colors::read(theme,appearance)?;
        let control=Rc::new(Control{window:Cell::new(HWND::default()),closing:Cell::new(false),window_reference:Cell::new(true),id:NEXT_ID.fetch_add(1,Ordering::Relaxed),notify,anchor:Cell::new(anchor),appearance:Cell::new(appearance)});
        let background=CreateSolidBrush(colors.background);let border=CreateSolidBrush(colors.border);
        let paint=Rc::new(Cell::new(Paint{font:HFONT::default(),background,border,colors}));
        let panel=Panel{window:HWND::default(),control:control.clone(),paint:paint.clone(),owner:source.unwrap_or(owner),standalone:source.is_some(),dpi:0,reading_control:HWND::default(),status:HWND::default(),inspection_control:HWND::default(),font:HFONT::default(),theme,appearance,colors,background,border,word,data,reading:String::new(),layout,replace:true,saving:false,headless,revision:0,checked_revision:None,check_due:None,checking:false,save_after_check:false,receiver,sender};
        if panel.background.is_invalid()||panel.border.is_invalid(){return Err(Error::from_thread());}
        let state=Rc::new(WindowState{panel:RefCell::new(panel),control:control.clone(),paint,_count:crate::tsf::Count::new()});
        let module=HINSTANCE(crate::tsf::module().0);
        let class=WNDCLASSW{lpfnWndProc:Some(procedure),hInstance:module,hCursor:LoadCursorW(None,IDC_ARROW)?,lpszClassName:w!("Shanjie.AddWord.Popup.v1"),..Default::default()};
        RegisterClassW(&class);
        let (width,height,x,y)={let panel=state.panel.borrow();
            // Create on the anchor's monitor, then size using our own HWND's DPI.
            let scale=|v:i32|v;
            let title_height=28*((panel.word.chars().count()+36)/24) as i32;
            let reading_height=30*((panel.word.chars().count()*5+23)/24).max(1) as i32;
            let (width,height)=(scale(440),scale(18+title_height+28+reading_height+8+68+64+50));
            let mut info=MONITORINFO{cbSize:std::mem::size_of::<MONITORINFO>() as u32,..Default::default()};
            GetMonitorInfoW(MonitorFromRect(&anchor,MONITOR_DEFAULTTONEAREST),&mut info).ok()?;
            let work=info.rcWork;
            let x=if panel.headless{-12000}else{anchor.left.max(work.left).min((work.right-width).max(work.left))};
            let y=if panel.headless{-12000}else if anchor.bottom+height<=work.bottom{anchor.bottom}else{(anchor.top-height).max(work.top)};
            (width,height,x,y)
        };
        let raw=Rc::into_raw(state.clone());
        let style=WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW;
        let created=CreateWindowExW(style,class.lpszClassName,w!("輕羽注音：新增詞條"),WS_POPUP|WS_BORDER,x,y,width,height,Some(owner),None,Some(module),Some(raw.cast()));
        let window=match created {Ok(w)=>w,Err(e)=>{if control.window_reference.replace(false){drop(Rc::from_raw(raw));}return Err(e);}};
        let handle=Box::new(Self{control});
        {let mut panel=state.panel.borrow_mut();panel.init_controls(window)?;panel.relayout()?;panel.inspect(true);}
        if !handle.control.closing.get(){
            SetPropW(window,w!("Shanjie.AddWord.Active.v1"),Some(HANDLE(1usize as _)))?;
            let _=ShowWindow(window,SW_SHOWNOACTIVATE);
            SetTimer(Some(window),1,100,None);
        }
        Ok(handle)
    }
}
impl Drop for Popup {fn drop(&mut self){self.close();}}
impl Panel {
    fn active(&self)->bool {self.control.active()}
    fn close(&self){self.control.close();}
    unsafe fn init_controls(&mut self,owner:HWND)->Result<()> {
        let dpi=GetDpiForWindow(owner).max(96) as i32;let scale=|v:i32|v*dpi/96;
        let title_height=28*((self.word.chars().count()+36)/24) as i32;
        let reading_height=30*((self.word.chars().count()*5+23)/24).max(1) as i32;
        let label_y=18+title_height;let reading_y=label_y+28;
        let inspection_y=reading_y+reading_height+8;let status_y=inspection_y+68;let button_y=status_y+64;
        self.font = CreateFontW(-scale(16),0,0,0,400,0,0,0,DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32, &crate::font::family());
        self.paint.set(Paint{font:self.font,background:self.background,border:self.border,colors:self.colors});
        let window=self.window;
        let label = |class:PCWSTR, text:&str, id:usize, x,y,w,h,style| -> Result<HWND> {
            let control = CreateWindowExW(WINDOW_EX_STYLE(0),class,PCWSTR(crate::wide(text).as_ptr()),
                WS_CHILD|WS_VISIBLE|WINDOW_STYLE(style),scale(x),scale(y),scale(w),scale(h),
                Some(window),Some(HMENU(id as _)),Some(HINSTANCE(crate::tsf::module().0)),None)?;
            SendMessageW(control,WM_SETFONT,Some(WPARAM(self.font.0 as usize)),Some(LPARAM(1))); Ok(control)
        };
        label(w!("STATIC"),&format!("加入使用者字典：{}",self.word),1,14,12,410,title_height,0)?;
        label(w!("STATIC"),"讀音（輸入注音重填；Ctrl+A 清空）",2,14,label_y,410,22,0)?;
        self.reading_control = label(w!("STATIC"),"正在取得讀音建議…",3,14,reading_y,410,reading_height,WS_BORDER.0)?;
        self.inspection_control=label(w!("STATIC"),"正在比對內建詞庫與目前模型…",5,14,inspection_y,410,64,0)?;
        self.status = label(w!("STATIC"),"請確認多音字；空白分節，Enter 加入，Esc 取消。",4,14,status_y,410,46,0)?;
        let add=label(w!("BUTTON"),"加入",10,236,button_y,88,32,BS_OWNERDRAW as u32)?;
        let cancel=label(w!("BUTTON"),"取消",11,336,button_y,88,32,BS_OWNERDRAW as u32)?;
        button::install(add)?; button::install(cancel)?;
        Ok(())
    }
    unsafe fn relayout(&mut self)->Result<()> {
        let anchor=self.control.anchor.get();
        let mut info=MONITORINFO{cbSize:std::mem::size_of::<MONITORINFO>() as u32,..Default::default()};
        GetMonitorInfoW(MonitorFromRect(&anchor,MONITOR_DEFAULTTONEAREST),&mut info).ok()?;
        // Move first so a monitor transition updates the HWND's actual DPI.
        if self.standalone&&!self.headless {
            SetWindowPos(self.window,None,anchor.left,anchor.bottom,0,0,SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE)?;
        }
        let dpi=GetDpiForWindow(self.window).max(96);
        let scale=|v:i32|v*dpi as i32/96;
        let title=28*((self.word.chars().count()+36)/24) as i32;
        let reading=30*((self.word.chars().count()*5+23)/24).max(1) as i32;
        let ry=18+title+28;let iy=ry+reading+8;let sy=iy+68;let by=sy+64;
        let width=scale(440);let height=scale(by+50);
        let work=info.rcWork;
        let x=if self.headless{-12000}else{anchor.left.clamp(work.left,(work.right-width).max(work.left))};
        let y=if self.headless{-12000}else if anchor.bottom+height<=work.bottom{anchor.bottom}else{(anchor.top-height).max(work.top)};
        SetWindowPos(self.window,Some(if self.standalone{HWND_TOPMOST}else{HWND_TOP}),x,y,width,height,SWP_NOACTIVATE)?;
        if self.dpi!=dpi {
            self.dpi=dpi;
            let font=CreateFontW(-scale(16),0,0,0,400,0,0,0,DEFAULT_CHARSET,OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH.0 as u32,&crate::font::family());
            if font.is_invalid(){return Err(Error::from_thread());}
            let old=self.font;self.font=font;
            self.paint.set(Paint{font,background:self.background,border:self.border,colors:self.colors});
            for (id,x,y,w,h) in [(1,14,12,410,title),(2,14,18+title,410,22),(3,14,ry,410,reading),(5,14,iy,410,64),(4,14,sy,410,46),(10,236,by,88,32),(11,336,by,88,32)]{
                let control=GetDlgItem(Some(self.window),id)?;
                SetWindowPos(control,None,scale(x),scale(y),scale(w),scale(h),SWP_NOZORDER|SWP_NOACTIVATE)?;
                SendMessageW(control,WM_SETFONT,Some(WPARAM(font.0 as usize)),Some(LPARAM(1)));
            }
            if !old.is_invalid(){let _=DeleteObject(old.into());}
        }
        Ok(())
    }
    fn display(&self) { unsafe { let _ = SetWindowTextW(self.reading_control,PCWSTR(crate::wide(&self.reading).as_ptr())); } }
    fn message(&self, text:&str) { unsafe { let _ = SetWindowTextW(self.status,PCWSTR(crate::wide(text).as_ptr())); } }
    fn reading_changed(&mut self) {
        self.revision=self.revision.wrapping_add(1);self.checked_revision=None;self.checking=false;
        self.check_due=Some(Instant::now()+Duration::from_millis(200));self.save_after_check=false;
        unsafe{let _=SetWindowTextW(self.inspection_control,w!("讀音已變更，正在重新比對…"));let _=SetWindowTextW(GetDlgItem(Some(self.window),10).unwrap_or_default(),w!("加入"));}
    }
    fn inspect(&mut self,suggest:bool) {
        self.checking=true;self.check_due=None;
        let (sender,data,word,revision)=(self.sender.clone(),self.data.clone(),self.word.clone(),self.revision);
        let reading=if suggest{None}else{Some(self.reading.trim_end_matches('-').to_owned())};
        let count=crate::tsf::Count::new();
        std::thread::spawn(move||{let _count=count;let _=sender.send(Answer::Inspected(revision,crate::broker::word_inspection(&data,&word,reading.as_deref())));});
    }
    fn save(&mut self) {
        if self.saving { return; }
        let reading = self.reading.trim_end_matches('-').to_owned();
        if let Err(e) = crate::profile::dictionary_content(&format!("{reading} {}",self.word)) {
            self.message(&e.to_string()); return;
        }
        if self.checked_revision!=Some(self.revision) {
            self.save_after_check=true;self.message("正在完成比對；已有詞條時會先提示，再由你確認加入。");
            if !self.checking {self.inspect(false);}return;
        }
        self.begin_save(reading);
    }
    fn begin_save(&mut self,reading:String) {
        self.saving = true; self.message("正在儲存…");
        let sender = self.sender.clone(); let data = self.data.clone(); let word = self.word.clone();
        let count=crate::tsf::Count::new();
        std::thread::spawn(move || { let _count=count;let _ = sender.send(Answer::Saved(crate::broker::word_request(&data,&word,Some(&reading)))); });
    }
    pub fn accepts(vk:usize, ctrl:bool, alt:bool, win:bool) -> bool {
        !alt && !win && (!ctrl || vk == 0x41) && ![0x10,0x11,0x12,0xa0,0xa1,0xa2,0xa3].contains(&vk)
    }
    pub fn key(&mut self, vk:usize, ch:Option<char>, ctrl:bool) {
        if vk == 27 { self.close(); return; }
        if self.saving { return; }
        if vk == 13 { self.save(); return; }
        if ctrl && vk == 0x41 { self.reading.clear(); self.replace = false; self.display();self.reading_changed(); return; }
        if vk == 8 {
            if self.replace { self.reading.clear(); self.replace = false; }
            else { self.reading.pop(); } self.display();self.reading_changed(); return;
        }
        if vk == 32 {
            if self.replace { self.reading.clear(); self.replace = false; }
            if !self.reading.is_empty() && !self.reading.ends_with('-') { self.reading.push('-'); }
        } else if let Some(ch) = ch {
            if self.replace { self.reading.clear(); self.replace = false; }
            if let Some(mark) = ['ˊ','ˇ','ˋ','˙'].into_iter().find(|&mark| self.layout.key_of_tone(mark) == Some(ch)) {
                if !self.reading.is_empty() && !self.reading.ends_with('-') { self.reading.push(mark); }
            } else if let Some((column,symbol)) = self.layout.symbol_of(ch) {
                if self.reading.ends_with(['ˊ','ˇ','ˋ','˙']) { self.reading.push('-'); }
                let at = self.reading.rfind('-').map_or(0,|i|i+1);
                let mut columns = [None;3];
                for c in self.reading[at..].chars() {
                    if let Some((i,_)) = self.layout.key_of_symbol(c).and_then(|k|self.layout.symbol_of(k)) { columns[i]=Some(c); }
                }
                columns[column] = Some(symbol); self.reading.truncate(at);
                self.reading.extend(columns.into_iter().flatten());
            }
        }
        self.reading.truncate(self.reading.char_indices().nth(255).map_or(self.reading.len(),|(i,_)|i));
        self.display();
        self.reading_changed();
    }
    unsafe fn poll(&mut self) {
        let foreground = GetForegroundWindow();
        if !self.headless&&(!IsWindow(Some(self.owner)).as_bool()||IsIconic(self.owner).as_bool()){self.close();return;}
        if !self.headless && !foreground.is_invalid() && GetAncestor(foreground,GA_ROOT) != GetAncestor(self.owner,GA_ROOT)
            && !(self.standalone&&GetAncestor(foreground,GA_ROOT)==self.window) { self.close(); return; }
        if self.standalone {
            // A source can raise itself after ShowWindow (including a topmost
            // source). Reassert only if it is actually above this transient panel.
            let source=GetAncestor(self.owner,GA_ROOT);
            let mut cursor=GetTopWindow(None).unwrap_or_default();
            for _ in 0..512 {
                if cursor.is_invalid()||cursor==self.window{break;}
                if cursor==source {
                    let _=SetWindowPos(self.window,Some(HWND_TOPMOST),0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);
                    break;
                }
                cursor=GetWindow(cursor,GW_HWNDNEXT).unwrap_or_default();
            }
        }
        if self.check_due.is_some_and(|due|Instant::now()>=due){self.inspect(false);}
        while let Ok(answer) = self.receiver.try_recv() {
            if !self.active() { continue; }
            match answer {
                Answer::Saved(result)=>{self.saving=false;match result{Ok(_)=>self.close(),Err(e)=>self.message(&e)}}
                Answer::Inspected(revision,result) if revision==self.revision=>{
                    self.checking=false;
                    match result {
                        Ok(info)=>{
                            if self.replace {self.reading=info.reading.clone();self.display();}
                            self.checked_revision=Some(revision);
                            let builtin=if info.builtin_exact{"已有同詞同讀音"}else if info.builtin_word{"已有此詞，讀音不同"}else{"未收錄此詞"};
                            let personal=if info.personal_exact{"已有同詞同讀音"}else if info.personal_word{"已有此詞，讀音不同"}else{"尚未加入"};
                            let model=match info.model_word{Some(true)=>"有此詞",Some(false)=>"無完整詞條",None=>"無法讀取，尚未確認"};
                            let text=format!("內建詞庫：{builtin}；個人詞庫：{personal}\n目前模型：{model}（{}{}）",info.model_id,if info.model_fallback{"，內建備援"}else{""});
                            let _=SetWindowTextW(self.inspection_control,PCWSTR(crate::wide(&text).as_ptr()));
                            let exists=info.builtin_word||info.personal_word||info.model_word==Some(true);
                            let _=SetWindowTextW(GetDlgItem(Some(self.window),10).unwrap_or_default(),if exists{w!("仍要加入")}else{w!("加入")});
                            if self.reading.is_empty(){self.message("找不到讀音，請直接輸入注音；空白分節。");}
                            else if exists{self.message("已有收錄；若要指定個人讀音或優先詞條，仍可按「仍要加入」。");}
                            else{self.message("請確認讀音；Enter 加入，Esc 取消。");}
                            let auto=std::mem::take(&mut self.save_after_check);
                            if auto&&!exists {self.begin_save(self.reading.trim_end_matches('-').into());}
                        },
                        Err(e)=>{self.save_after_check=false;self.display();self.message(&e);let _=SetWindowTextW(self.inspection_control,w!("比對未完成；草稿已保留，按加入可重試。"));}
                    }
                },
                _=>{}
            }
        }
    }
    pub fn set_theme(&mut self,theme:u32)->Result<()> {self.theme=theme;self.appearance=self.control.appearance.get();unsafe{self.refresh_colors()}}
    unsafe fn refresh_colors(&mut self)->Result<()> {
        let colors=Colors::read(self.theme,self.appearance)?;
        if colors!=self.colors {
            let background=CreateSolidBrush(colors.background);let border=CreateSolidBrush(colors.border);
            if background.is_invalid()||border.is_invalid(){if !background.is_invalid(){let _=DeleteObject(background.into());}if !border.is_invalid(){let _=DeleteObject(border.into());}return Err(Error::from_thread());}
            let old=(self.background,self.border);
            self.background=background;self.border=border;self.colors=colors;
            self.paint.set(Paint{font:self.font,background,border,colors});
            let _=DeleteObject(old.0.into());let _=DeleteObject(old.1.into());
            let _=InvalidateRect(Some(self.window),None,true);
            for id in [1,2,3,4,5,10,11]{if let Ok(control)=GetDlgItem(Some(self.window),id){let _=InvalidateRect(Some(control),None,true);}}
        }
        Ok(())
    }
}
unsafe fn draw_button(paint:Paint,draw:&DRAWITEMSTRUCT) {
        let selected=draw.itemState.0&ODS_SELECTED.0!=0;
        let primary=draw.CtlID==10;
        let accent=if primary{CreateSolidBrush(paint.colors.accent)}else{HBRUSH::default()};
        FillRect(draw.hDC,&draw.rcItem,if primary&&!accent.is_invalid(){accent}else if selected{paint.border}else{paint.background});FrameRect(draw.hDC,&draw.rcItem,paint.border);
        if !accent.is_invalid(){let _=DeleteObject(accent.into());}
        let old_font=SelectObject(draw.hDC,paint.font.into());SetBkMode(draw.hDC,TRANSPARENT);SetTextColor(draw.hDC,if primary{paint.colors.selected}else{paint.colors.text});
        let mut text=vec![0u16;GetWindowTextLengthW(draw.hwndItem) as usize+1];let n=GetWindowTextW(draw.hwndItem,&mut text);text.truncate(n as usize);
        let mut rect=draw.rcItem;DrawTextW(draw.hDC,&mut text,&mut rect,DT_SINGLELINE|DT_CENTER|DT_VCENTER|DT_NOPREFIX);
        if draw.itemState.0&ODS_FOCUS.0!=0{let mut focus=draw.rcItem;let _=InflateRect(&mut focus,-3,-3);let _=DrawFocusRect(draw.hDC,&focus);}
        SelectObject(draw.hDC,old_font);
    }
impl Drop for Panel {fn drop(&mut self){unsafe{
    if !self.font.is_invalid(){let _=DeleteObject(self.font.into());}
    if !self.background.is_invalid(){let _=DeleteObject(self.background.into());}
    if !self.border.is_invalid(){let _=DeleteObject(self.border.into());}
}}}
unsafe extern "system" fn procedure(window:HWND,message:u32,wp:WPARAM,lp:LPARAM)->LRESULT {
    if message==WM_NCCREATE {
        let raw=(*(lp.0 as *const CREATESTRUCTW)).lpCreateParams as *const WindowState;
        SetWindowLongPtrW(window,GWLP_USERDATA,raw as _);
        let state=&*raw;
        state.control.window.set(window);state.panel.borrow_mut().window=window;
    }
    let raw=GetWindowLongPtrW(window,GWLP_USERDATA) as *const WindowState;
    if raw.is_null(){return DefWindowProcW(window,message,wp,lp);}
    // Keep the native state alive if a synchronous callback destroys this HWND.
    Rc::increment_strong_count(raw);let state=Rc::from_raw(raw);
    match message {
        WM_NCDESTROY=>{
            SetWindowLongPtrW(window,GWLP_USERDATA,0);state.control.window.set(HWND::default());state.control.closing.set(true);
            if state.control.window_reference.replace(false){drop(Rc::from_raw(raw));}
        },
        WM_MOUSEACTIVATE=>return LRESULT(MA_NOACTIVATE as isize),
        WM_CHAR if state.panel.borrow().standalone=>return LRESULT(0),
        WM_KEYDOWN if state.panel.borrow().standalone=>{
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            let held=|vk:VIRTUAL_KEY|GetKeyState(vk.0 as i32) as u16&0x8000!=0;
            if Panel::accepts(wp.0,held(VK_CONTROL),held(VK_MENU),held(VK_LWIN)||held(VK_RWIN)){
                if wp.0==27{state.control.close();}
                else{
                    let mut key=shanjie_core::ffi::ShanjieKey{kind:0,ch:0,modifiers:0};
                    let ch=if crate::bridge::sj_translate(wp.0,lp.0,&mut key){char::from_u32(key.ch)}else{None};
                    let _=PostMessageW(Some(window),KEY,WPARAM(wp.0|((held(VK_CONTROL) as usize)<<16)),LPARAM(ch.map_or(0,|c|c as isize+1)));
                }
                return LRESULT(0);
            }
        },
        WM_CTLCOLORSTATIC=>{
            let paint=state.paint.get();let dc=HDC(wp.0 as _);SetBkColor(dc,paint.colors.background);SetTextColor(dc,paint.colors.text);return LRESULT(paint.background.0 as isize);
        },
        WM_ERASEBKGND=>{let mut rect=RECT::default();let _=GetClientRect(window,&mut rect);FillRect(HDC(wp.0 as _),&rect,state.paint.get().background);return LRESULT(1);},
        WM_DRAWITEM if lp.0!=0=>{draw_button(state.paint.get(),&*(lp.0 as *const DRAWITEMSTRUCT));return LRESULT(1);},
        CLOSE=>{
            // No panel/Data borrow crosses a Win32 focus/lifetime callback.
            let restore={let panel=state.panel.borrow();if panel.standalone&&GetForegroundWindow()==window{Some(panel.owner)}else{None}};
            let _=KillTimer(Some(window),1);let _=ShowWindow(window,SW_HIDE);
            if IsWindow(Some(window)).as_bool(){let _=DestroyWindow(window);}
            if let Some(owner)=restore{if IsWindow(Some(owner)).as_bool(){let _=SetForegroundWindow(owner);}}
            return LRESULT(0);
        },
        WM_DPICHANGED=>{let _=PostMessageW(Some(window),LAYOUT,WPARAM(0),LPARAM(0));return LRESULT(0);},
        WM_CLOSE=>{state.control.close();return LRESULT(0);},
        WM_COMMAND=>{
            let id=wp.0&0xffff;let notification=(wp.0>>16)&0xffff;
            if notification==BN_CLICKED as usize && [10,11].contains(&id) && !state.control.closing.get()
                && GetDlgItem(Some(window),id as i32).ok()==Some(HWND(lp.0 as _)) {
                if id==11{state.control.close();}else{let _=PostMessageW(Some(window),ACTION,WPARAM(id),LPARAM(0));}
            }
            return LRESULT(0);
        },
        KEY|ACTION|THEME|LAYOUT|WM_TIMER|WM_SETTINGCHANGE|WM_THEMECHANGED|WM_SYSCOLORCHANGE=>{
            if state.control.closing.get(){return LRESULT(0);}
            if let Ok(mut panel)=state.panel.try_borrow_mut(){match message {
                KEY=>panel.key(wp.0&0xffff,if lp.0==0{None}else{char::from_u32((lp.0-1) as u32)},wp.0&(1<<16)!=0),
                ACTION=>panel.save(),THEME=>{let _=panel.set_theme(wp.0 as u32);},
                LAYOUT=>{let _=panel.relayout();},
                WM_TIMER=>panel.poll(),_=>{let _=panel.refresh_colors();}
            }}else if message!=WM_TIMER {let _=PostMessageW(Some(window),message,wp,lp);}
            return LRESULT(0);
        },
        _=>{}
    }
    DefWindowProcW(window,message,wp,lp)
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn helper_uses_own_dpi_above_sources_with_different_awareness(){unsafe{
        let original=SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        struct Restore(DPI_AWARENESS_CONTEXT);impl Drop for Restore{fn drop(&mut self){unsafe{SetThreadDpiAwarenessContext(self.0);}}}
        let _restore=Restore(original);
        let helper=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,w!("STATIC"),w!(""),WS_POPUP,-12000,-12000,1,1,None,None,None,None).unwrap();
        for context in [DPI_AWARENESS_CONTEXT_UNAWARE,DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2]{
            SetThreadDpiAwarenessContext(context);
            let source=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,w!("STATIC"),w!(""),WS_POPUP|WS_VISIBLE,-12000,-12000,100,100,None,None,None,None).unwrap();
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let foreground=GetForegroundWindow();
            let p=Popup::open_with(helper,Some(source),RECT{left:0,top:0,right:100,bottom:30},"你好".into(),PathBuf::from("missing-fixture"),Layout::Standard,0,HWND::default(),Default::default(),true).unwrap();
            let window=p.window();let dpi=GetDpiForWindow(window) as i32;
            let mut rect=RECT::default();GetWindowRect(window,&mut rect).unwrap();
            assert_eq!((rect.right-rect.left,rect.bottom-rect.top),(440*dpi/96,294*dpi/96));
            assert!(GetWindowLongPtrW(window,GWL_EXSTYLE) as isize&WS_EX_TOPMOST.0 as isize!=0);
            assert_eq!(GetWindow(window,GW_OWNER).unwrap(),helper,"retain in-process owner");
            assert_eq!(GetForegroundWindow(),foreground,"show does not activate");
            SetWindowPos(source,Some(HWND_TOPMOST),0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE).unwrap();
            SendMessageW(window,WM_TIMER,Some(WPARAM(1)),Some(LPARAM(0)));
            let mut cursor=GetTopWindow(None).unwrap();
            for _ in 0..512 {
                assert_ne!(cursor,source,"source raising itself must not cover the panel");
                if cursor==window{break;}cursor=GetWindow(cursor,GW_HWNDNEXT).unwrap();
            }
            let font=HFONT(SendMessageW(GetDlgItem(Some(window),3).unwrap(),WM_GETFONT,None,None).0 as _);
            let mut metrics=LOGFONTW::default();GetObjectW(font.into(),std::mem::size_of::<LOGFONTW>() as i32,Some((&mut metrics as *mut LOGFONTW).cast()));
            assert_eq!(metrics.lfHeight,-16*dpi/96);
            p.key(27,None,false);
            let mut message=MSG::default();while PeekMessageW(&mut message,None,0,0,PM_REMOVE).as_bool(){DispatchMessageW(&message);}
            assert!(!IsWindow(Some(window)).as_bool());assert!(IsWindow(Some(source)).as_bool());let _=DestroyWindow(source);
        }
        let _=DestroyWindow(helper);
    }}
    #[test]fn standalone_cancel_escape_and_reopen_keep_source_alive(){unsafe{
        let module=HINSTANCE(crate::tsf::module().0);
        let helper=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,w!("STATIC"),w!("owned helper"),WS_POPUP,-12000,-12000,300,100,None,None,Some(module),None).unwrap();
        let source=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,w!("STATIC"),w!("回家"),WS_POPUP,-12000,-12000,300,100,None,None,Some(module),None).unwrap();
        for (i,theme) in [1,2,0,1,2,0].into_iter().enumerate(){
            let p=Popup::open_with(helper,Some(source),RECT{left:0,top:0,right:100,bottom:30},"回家".into(),
                PathBuf::from("owned-missing-test-data"),Layout::Standard,theme,HWND::default(),Default::default(),true).unwrap();
            let window=p.control.window.get();assert!(p.active());
            if i%2==0{
                let button=GetDlgItem(Some(window),11).unwrap();
                SendMessageW(window,WM_COMMAND,Some(WPARAM(11)),Some(LPARAM(button.0 as isize)));
            }else{p.key(27,None,false);}
            let until=Instant::now()+Duration::from_secs(1);
            while IsWindow(Some(window)).as_bool()&&Instant::now()<until{
                let mut m=MSG::default();while PeekMessageW(&mut m,None,0,0,PM_REMOVE).as_bool(){let _=TranslateMessage(&m);DispatchMessageW(&m);}
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(!IsWindow(Some(window)).as_bool());assert!(IsWindow(Some(source)).as_bool());
            let mut text=[0u16;8];let n=GetWindowTextW(source,&mut text);assert_eq!(String::from_utf16_lossy(&text[..n as usize]),"回家");
        }
        let _=DestroyWindow(source);let _=DestroyWindow(helper);
    }}
}
