//! Versioned model capabilities and immutable bundle identities, shared with the native loader.
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::collections::{BTreeSet,BTreeMap};
pub type Result<T> = std::result::Result<T,Box<dyn std::error::Error>>;
pub const PROFILE:&str="windows-bundle-v1";
pub const CAPABILITIES:&[&str]=&["lm.sjlm1","lm.classless","classes.sjcl1","map.sjwm2",
    "kn.sjkn2","trigram.sjt30001","semantic.sjtl1","semantic.sjtl2","semantic.sjtl3","semantic.sjtl4","semantic.sjtl5","semantic.sjtl6","colloquial.sjlm1"];
/// Roles bound to the main model's hash (their headers carry it), so they must declare it.
const PAIRED:&[&str]=&["classes","smoothing","trigram","trigram-chat","semantic"];
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub role:String,pub repository:String,pub release:String,pub filename:String,
    pub format_magic:String,pub size:u64,pub sha256:String,pub requires_assets:Vec<String>,
}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compatibility {
    pub target:String,pub profile_id:String,pub source_commit:String,pub state:String,
    pub checked_at:String,pub report:String,#[serde(default,skip_serializing_if="Option::is_none")]pub reason:Option<String>,
}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Advisory {pub code:String,pub title:String,pub body:String,pub measurements:Vec<Value>}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id:String,pub name:String,pub required_capabilities:Vec<String>,pub assets:Vec<Asset>,
    pub compatibility:Vec<Compatibility>,pub advisory_revision:String,pub advisories:Vec<Advisory>,
}
#[derive(Clone,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(rename="$schema",default,skip_serializing_if="Option::is_none")]pub schema:Option<String>,
    pub format:u32,pub revision:String,pub generated_at:String,pub example_only:bool,pub models:Vec<Model>,
}
pub fn digest(value:&Value)->String {format!("{:x}",Sha256::digest(serde_json::to_vec(value).unwrap()))}
pub fn semantic(mut value:Value)->Value {
    fn strip(v:&mut Value){match v {
        Value::Object(m)=>{for k in ["checked_at","measured_at","generated_at","revision"] {m.remove(k);}
            for (_,v) in m{strip(v);}},
        Value::Array(a)=>for v in a{strip(v)},_=>{}
    }}
    strip(&mut value);value
}
pub fn identity(m:&Model)->String {
    let mut assets=m.assets.clone();assets.sort_by(|a,b|a.role.cmp(&b.role).then(a.sha256.cmp(&b.sha256)));
    let mut caps=m.required_capabilities.clone();caps.sort();
    format!("bundle-{}",digest(&json!({"assets":assets,"required_capabilities":caps})))
}
pub fn advisory_revision(m:&Model)->String {digest(&semantic(serde_json::to_value(&m.advisories).unwrap()))}
pub fn safe_name(s:&str,max:usize)->bool {
    !s.is_empty()&&s.len()<=max&&s.as_bytes()[0].is_ascii_alphanumeric()
        &&s.bytes().all(|c|c.is_ascii_alphanumeric()||b"._-".contains(&c))&&!s.contains("..")
}
fn fail<T>(s:&str)->Result<T>{Err(s.into())}
// Receipts retain their original repository as part of their immutable bundle ID.
// Downloads try upstream first, then the mirror; routing never rewrites receipts.
fn trusted_repository(repository:&str)->bool {
    matches!(repository,"tavricccc/shanjie-upstream-backup"|"Nanako0129/BopoMola"|"Nanako0129/shanjie")
}
pub fn asset_capability(a:&Asset)->Result<Option<&'static str>> {
    let cap=match (a.role.as_str(),a.format_magic.as_str(),a.filename.as_str()) {
        ("bigram","SJLM0001","bigram.sjlm")=>Some("lm.sjlm1"),
        ("classes","SJCL0001","classes.sjc")=>Some("classes.sjcl1"),
        ("smoothing","SJKN0002","kn.sjkn")=>Some("kn.sjkn2"),
        // The formal profile's table and the chat profile's (upstream lm.rs tri_file).
        ("trigram","SJT30001","trigram.sjt3")|("trigram-chat","SJT30001","trigram-chat.sjt3")=>Some("trigram.sjt30001"),
        // 常談: a word-pair table the rerank reads beside the small model, not a main model.
        ("colloquial","SJLM0001","colloquial.sjlm")=>Some("colloquial.sjlm1"),
        ("semantic","SJTL0001","tinylm.sjtl")=>Some("semantic.sjtl1"),
        ("semantic","SJTL0002","tinylm.sjtl")=>Some("semantic.sjtl2"),
        ("semantic","SJTL0003","tinylm.sjtl")=>Some("semantic.sjtl3"),
        ("semantic","SJTL0004","tinylm.sjtl")=>Some("semantic.sjtl4"),
        ("semantic","SJTL0005","tinylm.sjtl")=>Some("semantic.sjtl5"),
        ("semantic","SJTL0006","tinylm.sjtl")=>Some("semantic.sjtl6"),
        ("attribution","TEXT0001","colloquial-attribution.tsv")=>None,
        ("license","TEXT0001",name) if name.ends_with(".NOTICE.txt")||name=="LICENSE.txt"=>None,
        _=>return fail("模型含未知格式／附件角色，需要更新核心。"),
    };Ok(cap)
}
pub fn validate(m:&Model)->Result<()> {
    if !crate::models::valid_id(&m.id)||m.name.is_empty()||m.name.chars().count()>240
        ||m.assets.is_empty()||m.assets.len()>16||m.advisories.len()>32||m.compatibility.len()>128 {return fail("模型資訊格式有誤。");}
    let mut names=BTreeSet::new();let mut roles=BTreeSet::new();let mut caps=BTreeSet::from(["map.sjwm2"]);
    let hashes:BTreeSet<_>=m.assets.iter().map(|a|a.sha256.as_str()).collect();
    for a in &m.assets {
        if !trusted_repository(&a.repository)||!safe_name(&a.release,96)||!safe_name(&a.filename,120)
            ||!crate::models::digest_ok(&a.sha256)||a.sha256!=a.sha256.to_ascii_lowercase()
            ||a.size==0||a.size>1073741824||!names.insert(a.filename.as_str())
            ||!roles.insert(a.role.as_str())||a.requires_assets.len()>16 {return fail("模型附件來源或身份無效。");}
        if let Some(c)=asset_capability(a)? {caps.insert(c);}
        for h in &a.requires_assets {if !hashes.contains(h.as_str())||h==&a.sha256{return fail("模型附件依賴有誤。");}}
    }
    if !roles.contains("bigram"){return fail("缺少主模型。");}
    let main=m.assets.iter().find(|a|a.role=="bigram").unwrap();
    for a in &m.assets {
        if PAIRED.contains(&a.role.as_str())&&!a.requires_assets.contains(&main.sha256){return fail("附加模型未聲明主模型依賴。");}
        if a.role=="colloquial"&&!roles.contains("semantic"){return fail("口語詞頻表只用於語意校正，需與語意模型同組。");}
        if a.role=="semantic" {
            if let Some(kn)=m.assets.iter().find(|a|a.role=="smoothing"){
                if !a.requires_assets.contains(&kn.sha256){return fail("語意模型未聲明平滑模型依賴。");}
            }
        }
    }
    if !roles.contains("classes"){caps.insert("lm.classless");}
    let mut graph:BTreeMap<&str,Vec<&str>>=m.assets.iter().map(|a|(a.sha256.as_str(),a.requires_assets.iter().map(String::as_str).collect())).collect();
    while !graph.is_empty(){
        let leaves:BTreeSet<_>=graph.iter().filter(|(_,d)|d.is_empty()).map(|(h,_)|*h).collect();
        if leaves.is_empty(){return fail("模型附件依賴有環。");}
        graph.retain(|h,_|!leaves.contains(h));for d in graph.values_mut(){d.retain(|h|!leaves.contains(h));}
    }
    let requested:BTreeSet<_>=m.required_capabilities.iter().map(String::as_str).collect();
    if requested!=caps||requested.len()!=m.required_capabilities.len(){return fail("模型所需能力與附件不符。");}
    for a in &m.advisories {
        if !safe_name(&a.code,96)||a.title.is_empty()||a.title.chars().count()>120||a.body.is_empty()
            ||a.body.chars().count()>4000||a.measurements.len()>64{return fail("模型備註格式有誤。");}
        for n in &a.measurements {
            let count=n["sample_count"].as_u64().ok_or("評測分母有誤。")?;
            let b=n["baseline"].as_f64().ok_or("評測資料有誤。")?;
            let c=n["candidate"].as_f64().ok_or("評測資料有誤。")?;
            if count==0||!b.is_finite()||!c.is_finite()||b<0.0||c<0.0
                ||(n["unit"]=="sentences"&&(b>count as f64||c>count as f64)){return fail("評測數字超出範圍。");}
        }
    }
    if m.id!=identity(m)||m.advisory_revision!=advisory_revision(m){return fail("模型或備註的內容識別不符。");}
    Ok(())
}
pub fn usable(m:&Model)->bool {
    if !cfg!(windows){return false;} // Model catalog v2 targets Windows only.
    let target=if cfg!(target_pointer_width="32"){"windows-x86"}else{"windows-x64"};
    validate(m).is_ok()&&m.compatibility.iter().any(|c|c.target==target&&c.profile_id==PROFILE
        &&c.state=="usable"&&c.source_commit.len()==40&&c.source_commit.bytes().all(|b|b.is_ascii_hexdigit())
        &&c.report.starts_with("reports/")&&!c.report.contains(".."))
}
pub fn parse(bytes:&[u8])->Result<Catalog>{
    if bytes.len()>8*1024*1024{return fail("線上模型清單過大。");}
    let mut c:Catalog=serde_json::from_slice(bytes)?;
    if c.format!=2||c.example_only||c.models.len()>1000||c.revision!=digest(&semantic(serde_json::to_value(&c)?)){return fail("模型清單格式或修訂無效。");}
    let mut ids=BTreeSet::new();
    for m in &c.models {if !ids.insert(m.id.as_str()){return fail("模型識別重複。");}}
    // The list as a whole is signed by its revision; one entry this build cannot check only drops that entry.
    c.models.retain(|m|if m.required_capabilities.iter().all(|x|CAPABILITIES.contains(&x.as_str())){validate(m).is_ok()}
        else {m.id==identity(m)&&m.advisory_revision==advisory_revision(m)
            &&m.assets.iter().all(|a|trusted_repository(&a.repository)&&safe_name(&a.filename,120)&&safe_name(&a.release,96))});
    Ok(c)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn signed(mut v:Value)->Vec<u8>{v["revision"]=Value::String(digest(&semantic(v.clone())));serde_json::to_vec(&v).unwrap()}
    fn model(id:&str,role:&str,file:&str)->Value{serde_json::json!({"id":id,"name":"n","required_capabilities":["lm.sjlm1","lm.classless","map.sjwm2"],
        "assets":[{"role":role,"repository":"tavricccc/shanjie-upstream-backup","release":"r","filename":file,"format_magic":"SJLM0001","size":1,"sha256":"a".repeat(64),"requires_assets":[]}],
        "compatibility":[],"advisory_revision":"","advisories":[]})}
    #[test]
    fn an_entry_that_fails_validation_is_dropped_not_the_list(){
        let list=serde_json::json!({"format":2,"revision":"","generated_at":"2026-10-30T15:40:05+08:00","example_only":false,"models":[model("bad","bigram","colloquial.sjlm")]});
        assert!(parse(&signed(list)).unwrap().models.is_empty());
    }
    #[test]
    fn a_changed_list_is_still_refused(){
        let mut list:Value=serde_json::from_slice(&signed(serde_json::json!({"format":2,"revision":"","generated_at":"t","example_only":false,"models":[]}))).unwrap();
        list["models"]=serde_json::json!([model("added","bigram","bigram.sjlm")]);
        assert!(parse(&serde_json::to_vec(&list).unwrap()).is_err());
    }
    fn receipt(repository:&str)->Model {
        let mut m:Model=serde_json::from_value(model("pending","bigram","bigram.sjlm")).unwrap();
        m.assets[0].repository=repository.into();
        m.id=identity(&m);m.advisory_revision=advisory_revision(&m);m
    }
    #[test]
    fn official_aliases_and_mirror_receipts_validate_without_changing_their_identity(){
        let old=receipt("Nanako0129/shanjie");let official=receipt("Nanako0129/BopoMola");let mirror=receipt("tavricccc/shanjie-upstream-backup");
        let old_json=serde_json::to_vec(&old).unwrap();
        assert_ne!(old.id,official.id,"repository remains part of the immutable identity");
        assert_ne!(old.id,mirror.id,"repository remains part of the immutable identity");
        assert!(validate(&old).is_ok()&&validate(&official).is_ok()&&validate(&mirror).is_ok());
        assert_eq!(serde_json::to_vec(&old).unwrap(),old_json,"validation must not migrate a receipt");
        let list=json!({"format":2,"revision":"","generated_at":"t","example_only":false,"models":[old,official,mirror]});
        assert_eq!(parse(&signed(list)).unwrap().models.len(),3,"legacy and current catalog sources validate together");
    }
    #[test]
    fn legacy_compatibility_does_not_accept_other_sources_or_rewritten_receipts(){
        assert!(validate(&receipt("untrusted/shanjie")).is_err());
        assert!(validate(&receipt("nanako0129/shanjie-other")).is_err());
        let mut rewritten=receipt("Nanako0129/shanjie");
        rewritten.assets[0].repository="tavricccc/shanjie-upstream-backup".into();
        assert!(validate(&rewritten).is_err(),"changing the source does not preserve the bundle identity");
        let list=json!({"format":2,"revision":"","generated_at":"t","example_only":false,"models":[receipt("untrusted/shanjie")]});
        assert!(parse(&signed(list)).unwrap().models.is_empty());
    }
    #[test]
    fn sjtl5_and_sjtl6_bundles_validate_while_unknown_versions_are_refused(){
        let main="1".repeat(64);
        let kn="2".repeat(64);
        let mut deps=vec![main.clone(),kn.clone()];deps.sort();
        let make=|magic:&str,cap:&str|{
            let mut m=Model{
                id:String::new(),name:format!("semantic-{magic}"),
                required_capabilities:vec!["colloquial.sjlm1".into(),"kn.sjkn2".into(),"lm.classless".into(),"lm.sjlm1".into(),"map.sjwm2".into(),cap.into()],
                assets:vec![
                    Asset{role:"bigram".into(),repository:"Nanako0129/shanjie".into(),release:"sj-lm-7".into(),filename:"bigram.sjlm".into(),format_magic:"SJLM0001".into(),size:10,sha256:main.clone(),requires_assets:vec![]},
                    Asset{role:"smoothing".into(),repository:"Nanako0129/shanjie".into(),release:"sj-kn-2".into(),filename:"kn.sjkn".into(),format_magic:"SJKN0002".into(),size:10,sha256:kn.clone(),requires_assets:vec![main.clone()]},
                    Asset{role:"semantic".into(),repository:"Nanako0129/shanjie".into(),release:"sj-sr-10-31m".into(),filename:"tinylm.sjtl".into(),format_magic:magic.into(),size:10,sha256:"3".repeat(64),requires_assets:deps.clone()},
                    Asset{role:"colloquial".into(),repository:"Nanako0129/shanjie".into(),release:"sj-cl-2".into(),filename:"colloquial.sjlm".into(),format_magic:"SJLM0001".into(),size:10,sha256:"4".repeat(64),requires_assets:vec![]},
                ],
                compatibility:vec![],advisory_revision:String::new(),advisories:vec![],
            };
            m.id=identity(&m);m.advisory_revision=advisory_revision(&m);m
        };
        for (magic,cap) in [("SJTL0001","semantic.sjtl1"),("SJTL0004","semantic.sjtl4"),("SJTL0005","semantic.sjtl5"),("SJTL0006","semantic.sjtl6")] {
            let m=make(magic,cap);
            assert!(validate(&m).is_ok(),"{magic} should validate");
            let list=json!({"format":2,"revision":"","generated_at":"t","example_only":false,"models":[m]});
            assert_eq!(parse(&signed(list)).unwrap().models.len(),1,"{magic} should parse");
        }
        let unknown=make("SJTL0007","semantic.sjtl7");
        assert!(validate(&unknown).is_err(),"unknown SJTL0007 must fail validation");
    }
}
