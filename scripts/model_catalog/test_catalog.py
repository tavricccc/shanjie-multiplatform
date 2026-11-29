import copy,unittest,uuid,pathlib,urllib.error,contextlib,shutil,subprocess
from unittest.mock import patch
import catalog as c
@contextlib.contextmanager
def fixture():
    # Keep failure evidence in the ignored build tree instead of deleting fixtures.
    root=c.ROOT/"build/model-catalog-tests";root.mkdir(parents=True,exist_ok=True)
    path=root/uuid.uuid4().hex;path.mkdir();yield path
class Contract(unittest.TestCase):
    def bundle(self):
        a={"role":"bigram","repository":c.UPSTREAM,"release":"SJ-new-name","filename":"bigram.sjlm","format_magic":"SJLM0001","size":128,"sha256":"a"*64,"requires_assets":[]}
        m=c.model([a],"New naming supported")
        m["compatibility"]=[{"target":"windows-x64","profile_id":c.PROFILE,"source_commit":"1"*40,"state":"usable","checked_at":"2026-10-27T00:00:00Z","report":"reports/"+'b'*64+".json"}]
        return m
    def catalog(self,m):
        x={"format":2,"example_only":False,"models":[m],"generated_at":c.now()};x["revision"]=c.digest(c.semantic(x));return x
    def test_known_format_new_release_name(self):c.validate(self.catalog(self.bundle()))
    def test_discovery_uses_bopomola_urls_and_preserves_existing_bundle_identity(self):
        legacy=self.bundle()
        asset=legacy["assets"][0]
        asset.update(repository="Nanako0129/shanjie",release="sj-lm-7-9.7m")
        legacy["id"]=c.model(legacy["assets"],legacy["name"])["id"]
        release={"id":1,"tag_name":"sj-lm-7-9.7m","prerelease":False,"assets":[{
            "id":2,"name":"bigram.sjlm","size":asset["size"],"digest":"sha256:"+asset["sha256"],
            "browser_download_url":"https://github.com/Nanako0129/BopoMola/releases/download/sj-lm-7-9.7m/bigram.sjlm"}]}
        for previous in ([],[legacy]):
            with self.subTest(previous=bool(previous)),fixture() as out:
                header=out/"model";header.write_bytes(b"SJLM0001")
                with patch.object(c,"releases",return_value=[release]),patch.object(c,"previous",return_value=(None,{"models":previous},{})),patch.object(c,"download",return_value=header) as download:
                    c.discover(out)
                download.assert_called_once_with(release["assets"][0],out/"assets")
                plan=c.read(out/"plan.json")
                self.assertEqual(c.HOSTS["Nanako0129/shanjie"][0],"Nanako0129/BopoMola")
                self.assertEqual(plan["sources"][0]["repository"],"Nanako0129/shanjie")
                candidate,=plan["candidates"]
                self.assertEqual(candidate["id"],legacy["id"])
                self.assertEqual(candidate["assets"],legacy["assets"])
    def test_regression_is_advisory_not_availability_gate(self):
        m=self.bundle();m["advisories"]=[{"code":"quality-regression","title":"Lower score","body":"Still usable","measurements":[{"sample_count":20,"unit":"sentences","baseline":20,"candidate":0}]}]
        m["advisory_revision"]=c.digest(c.semantic(m["advisories"]));c.validate(self.catalog(m))
    def test_unmeasured_is_still_usable(self):
        m=self.bundle();m["advisories"]=[{"code":"not-evaluated","title":"Unmeasured","body":"No comparison","measurements":[]}]
        m["advisory_revision"]=c.digest(c.semantic(m["advisories"]));c.validate(self.catalog(m))
    def test_clock_changes_do_not_change_revision(self):
        x=self.catalog(self.bundle());y=copy.deepcopy(x);y["generated_at"]="tomorrow";y["models"][0]["compatibility"][0]["checked_at"]="later"
        self.assertEqual(c.digest(c.semantic(x)),c.digest(c.semantic(y)))
    def test_example_cannot_publish(self):
        x=self.catalog(self.bundle());x["example_only"]=True
        with self.assertRaises(ValueError):c.validate(x)
    def test_empty_catalog_cannot_replace_last_good_data(self):
        x=self.catalog(self.bundle());x["models"]=[];x["revision"]=c.digest(c.semantic(x))
        with self.assertRaises(ValueError):c.validate(x)
    def test_changed_asset_cannot_keep_identity(self):
        m=self.bundle();m["assets"][0]["sha256"]="c"*64
        with self.assertRaises(ValueError):c.validate(self.catalog(m))
    def test_path_traversal_and_other_repository(self):
        for key,value in [("filename","../escape"),("repository","someone/else")]:
            m=self.bundle();m["assets"][0][key]=value
            m["id"]=c.model(m["assets"],m["name"])["id"]
            with self.assertRaises(ValueError):c.validate(self.catalog(m))
    def test_unknown_result_cannot_become_usable(self):
        m=self.bundle();m["compatibility"][0]["state"]="unverified"
        with self.assertRaises(ValueError):c.validate(self.catalog(m))
    def test_missing_dependency(self):
        m=self.bundle();m["assets"][0]["requires_assets"]=["c"*64];m["id"]=c.model(m["assets"],m["name"])["id"]
        with self.assertRaises(ValueError):c.validate(self.catalog(m))
    def test_incorrect_denominator(self):
        m=self.bundle();m["advisories"]=[{"code":"evaluation","title":"Bad","body":"Bad","measurements":[{"sample_count":20,"unit":"sentences","baseline":21,"candidate":0}]}]
        m["advisory_revision"]=c.digest(c.semantic(m["advisories"]))
        with self.assertRaises(ValueError):c.validate(self.catalog(m))
    def test_colloquial_needs_the_small_model(self):
        m=self.bundle();m["assets"].append({"role":"colloquial","repository":c.UPSTREAM,"release":"SJ-cl","filename":"colloquial.sjlm","format_magic":"SJLM0001","size":64,"sha256":"d"*64,"requires_assets":[]})
        m.update({k:v for k,v in c.model(m["assets"],m["name"]).items() if k in ("id","required_capabilities")})
        with self.assertRaisesRegex(ValueError,"small model"):c.validate(self.catalog(m))
    def test_discovery_offers_the_complete_set_and_finds_the_builtin_by_its_model_files(self):
        main="1"*64;kn="3"*64
        # Each release with its asset names and the header bytes the discovery reads (magic, then the pairing hashes).
        def head(magic,at=(),pad=256):
            b=bytearray(pad);b[:8]=magic.encode()
            for offset,sha in at:b[offset:offset+32]=bytes.fromhex(sha)
            return bytes(b)
        files={"bigram.sjlm":(main,head("SJLM0001")),"classes.sjc":("2"*64,head("SJCL0001",[(8,main)])),
               "kn.sjkn":(kn,head("SJKN0002",[(12,main)])),"trigram.sjt3":("4"*64,head("SJT30001",[(20,main)])),
               "trigram-chat.sjt3":("5"*64,head("SJT30001",[(20,main)])),"tinylm.sjtl":("6"*64,head("SJTL0004",[(68,main),(212,kn)])),
               "colloquial.sjlm":("7"*64,head("SJLM0001")),"colloquial-attribution.tsv":("8"*64,b"unit\tlicense\n"),"sj-cl.NOTICE.txt":("9"*64,b"notice\n")}
        rows=[{"id":i,"tag_name":f"sj-{i}","prerelease":False,"draft":False,"assets":[]} for i in range(7)]
        for i,names in enumerate([["bigram.sjlm"],["classes.sjc"],["kn.sjkn"],["trigram.sjt3"],["trigram-chat.sjt3"],["tinylm.sjtl"],["colloquial.sjlm","colloquial-attribution.tsv","sj-cl.NOTICE.txt"]]):
            for name in names:
                rows[i]["assets"].append({"id":100+len(name),"name":name,"size":len(files[name][1]),"digest":"sha256:"+files[name][0],
                                          "browser_download_url":f"https://github.com/{c.UPSTREAM}/releases/download/sj-{i}/{name}"})
        sources={"format":2,"builtin":{"assets":[{"role":r,"sha256":files[f][0]} for r,f in [("bigram","bigram.sjlm"),("classes","classes.sjc"),("smoothing","kn.sjkn"),
                 ("trigram","trigram.sjt3"),("trigram-chat","trigram-chat.sjt3"),("semantic","tinylm.sjtl"),("colloquial","colloquial.sjlm"),("attribution","colloquial-attribution.tsv")]]}}
        with fixture() as tmp:
            out=pathlib.Path(tmp)
            def download(a,cache):
                path=out/a["name"];path.write_bytes(files[a["name"]][1]);return path
            real_read=c.read
            with patch.object(c,"releases",return_value=rows),patch.object(c,"previous",return_value=(None,{"format":2,"models":[]},{})),\
                 patch.object(c,"download",side_effect=download),patch.object(c,"read",side_effect=lambda p:sources if str(p).endswith("MODEL-SOURCES.json") else real_read(p)):
                c.discover(out)
            plan=c.read(out/"plan.json")
        complete=[m for m in plan["candidates"] if len(m["assets"])==9]
        self.assertEqual(len(complete),1,"one complete set: every model file with the 常談 notices")
        self.assertEqual(plan["baseline"],complete[0]["id"],"the NOTICE riding with 常談 does not hide the built-in set")
        semantic=next(a for a in complete[0]["assets"] if a["role"]=="semantic")
        self.assertEqual(semantic["requires_assets"],sorted([main,kn]),"the small model needs its model and the KN it was tuned on")
        self.assertIn("colloquial.sjlm1",complete[0]["required_capabilities"])
        self.assertTrue(all(any(a["role"]=="bigram" for a in m["assets"]) for m in plan["candidates"]),"常談 is never a main model")
    def test_discovery_and_validation_support_sjtl5_and_sjtl6_with_kn_pairing(self):
        main="1"*64;kn="3"*64
        def head(magic,at=(),extra=b"",pad=256):
            b=bytearray(pad);b[:8]=magic.encode()
            for offset,sha in at:b[offset:offset+32]=bytes.fromhex(sha)
            if extra:b[244:244+len(extra)]=extra
            return bytes(b)
        for magic,cap,extra in [
            ("SJTL0005","semantic.sjtl5",(62).to_bytes(4,"little")),
            ("SJTL0006","semantic.sjtl6",(62).to_bytes(4,"little")+(1).to_bytes(4,"little")+(4).to_bytes(4,"little")),
        ]:
            files={"bigram.sjlm":(main,head("SJLM0001")),"kn.sjkn":(kn,head("SJKN0002",[(12,main)])),
                   "tinylm.sjtl":("6"*64,head(magic,[(68,main),(212,kn)],extra)),"colloquial.sjlm":("7"*64,head("SJLM0001"))}
            rows=[{"id":i,"tag_name":f"sj-{i}","prerelease":False,"draft":False,"assets":[
                {"id":100+i,"name":name,"size":len(files[name][1]),"digest":"sha256:"+files[name][0],
                 "browser_download_url":f"https://github.com/{c.UPSTREAM}/releases/download/sj-{i}/{name}"}]}
                for i,name in enumerate(["bigram.sjlm","kn.sjkn","tinylm.sjtl","colloquial.sjlm"])]
            sources={"format":2,"builtin":{"assets":[{"role":r,"sha256":files[f][0]} for r,f in [("bigram","bigram.sjlm"),("smoothing","kn.sjkn"),("semantic","tinylm.sjtl"),("colloquial","colloquial.sjlm")]]}}
            with fixture() as tmp:
                out=pathlib.Path(tmp)
                def download(a,cache):
                    path=out/a["name"];path.write_bytes(files[a["name"]][1]);return path
                real_read=c.read
                with patch.object(c,"releases",return_value=rows),patch.object(c,"previous",return_value=(None,{"format":2,"models":[]},{})),\
                     patch.object(c,"download",side_effect=download),patch.object(c,"read",side_effect=lambda p:sources if str(p).endswith("MODEL-SOURCES.json") else real_read(p)):
                    c.discover(out)
                plan=c.read(out/"plan.json")
            complete=[m for m in plan["candidates"] if len(m["assets"])==4]
            self.assertEqual(len(complete),1,f"{magic} should assemble one complete bundle")
            m=complete[0]
            semantic=next(a for a in m["assets"] if a["role"]=="semantic")
            self.assertEqual(semantic["format_magic"],magic)
            self.assertEqual(semantic["requires_assets"],sorted([main,kn]),f"{magic} must record KN pairing from offset 212..244")
            self.assertIn(cap,m["required_capabilities"])
            m["compatibility"]=[{"target":"windows-x64","profile_id":c.PROFILE,"source_commit":"1"*40,"state":"usable","checked_at":"2026-11-23T00:00:00Z","report":"reports/"+"b"*64+".json"}]
            c.validate(self.catalog(m))
    def test_earlier_entries_the_contract_now_refuses_are_not_carried_over(self):
        good=self.bundle();old=self.bundle()
        # An older generator published 常談 alone as a main model; that entry must not block a new list.
        old["assets"][0].update(filename="colloquial.sjlm",release="sj-cl");old["id"]=c.model(old["assets"],old["name"])["id"]
        self.assertTrue(c.valid_model(good));self.assertFalse(c.valid_model(old))
    def test_complete_release_pagination(self):
        with patch.object(c,"api",side_effect=[[{"draft":False}]*100,[{"draft":True},{"draft":False}]]) as call:
            self.assertEqual(len(c.releases()),101);self.assertEqual(call.call_count,2)
    def test_model_releases_try_author_then_mirror_only_on_read_failure(self):
        with patch.object(c,"api",return_value=[]) as call:
            self.assertEqual(c.releases(),[])
            call.assert_called_once_with(f"repos/{c.HOSTS[c.UPSTREAM][0]}/releases?per_page=100&page=1")
        with patch.object(c,"api",side_effect=[urllib.error.URLError("unavailable"),[{"draft":False}]]) as call:
            self.assertEqual(c.releases(),[{"draft":False}])
            self.assertIn(c.HOSTS[c.UPSTREAM][0],call.call_args_list[0].args[0])
            self.assertIn(c.MIRROR,call.call_args_list[1].args[0])
        with patch.object(c,"api",side_effect=urllib.error.URLError("unavailable")):
            with self.assertRaises(urllib.error.URLError):c.releases()
    def test_only_model_downloads_use_the_asset_mirror(self):
        response=object()
        url=f"https://github.com/{c.UPSTREAM}/releases/download/model-v6/bigram.sjlm"
        with patch.object(c.urllib.request,"urlopen",side_effect=[urllib.error.URLError("offline"),response]) as call:
            self.assertIs(c.request(url),response)
            self.assertEqual([x.args[0].full_url for x in call.call_args_list],[url,url.replace(c.UPSTREAM,c.MIRROR)])
        url=f"https://api.github.com/repos/{c.REPO}/releases"
        with patch.object(c.urllib.request,"urlopen",side_effect=urllib.error.URLError("offline")) as call:
            with self.assertRaises(urllib.error.URLError):c.request(url)
            self.assertEqual(call.call_count,1)
    def test_renamed_author_repository_keeps_the_source_identity(self):
        renamed="Nanako0129/BopoMola"
        self.assertEqual(c.HOSTS[c.UPSTREAM][0],renamed)
        for host in (renamed,c.UPSTREAM):
            self.assertEqual(c.url_source(f"https://github.com/{host}/releases/download/sj-1/bigram.sjlm","sj-1","bigram.sjlm"),c.UPSTREAM)
        self.assertEqual(c.url_source(f"https://github.com/{c.MIRROR}/releases/download/sj-1/bigram.sjlm","sj-1","bigram.sjlm"),c.MIRROR)
        self.assertIsNone(c.url_source("https://github.com/someone/BopoMola/releases/download/sj-1/bigram.sjlm","sj-1","bigram.sjlm"))
        self.assertIsNone(c.url_source(f"https://github.com/{renamed}/releases/download/sj-2/bigram.sjlm","sj-1","bigram.sjlm"))
        response=object();url=f"https://github.com/{renamed}/releases/download/model-v6/bigram.sjlm"
        with patch.object(c.urllib.request,"urlopen",side_effect=[urllib.error.URLError("offline"),response]) as call:
            self.assertIs(c.request(url),response)
            self.assertEqual([x.args[0].full_url for x in call.call_args_list],[url,url.replace(renamed,c.MIRROR)])
    def test_existing_mirror_bundle_keeps_its_identity(self):
        author=self.bundle();mirror=copy.deepcopy(author)
        mirror["assets"][0]["repository"]=c.MIRROR
        mirror["id"]=c.model(mirror["assets"],mirror["name"])["id"]
        before=copy.deepcopy(mirror)
        c.validate(self.catalog(mirror))
        self.assertEqual(mirror,before)
        self.assertNotEqual(author["id"],mirror["id"])
    def test_partial_snapshot_does_not_succeed(self):
        with patch.object(c,"api",side_effect=[["first"]*100,RuntimeError("rate limited")]):
            with self.assertRaises(Exception):c.releases()
    def publication(self,folder):
        catalog=self.catalog(self.bundle());state={"format":1,"sources":[],"pending":[]}
        c.write(folder/"publication/MODEL-CATALOG-V2.json",catalog)
        c.write(folder/"publication/MODEL-CATALOG-STATE.json",state)
        files={name:c.filehash(folder/"publication"/name) for name in ("MODEL-CATALOG-V2.json","MODEL-CATALOG-STATE.json")}
        plan={"head":"a"*40,"source_commit":"1"*40,"files":files,"sources":[]};c.write(folder/"publication-plan.json",plan)
        return catalog,state,plan
    def test_missing_or_duplicate_architecture_evidence_stops_assembly(self):
        with fixture() as tmp:
            p=pathlib.Path(tmp);m=self.bundle()
            c.write(p/"plan.json",{"candidates":[m]});r={"id":m["id"],"target":"windows-x64"}
            c.write(p/"windows-x64/results.json",[r])
            with self.assertRaisesRegex(ValueError,"architecture"):c.assemble(p)
            c.write(p/"windows-x86/results.json",[dict(r,target="windows-x86"),r])
            with self.assertRaisesRegex(ValueError,"architecture"):c.assemble(p)
    def test_semantic_rerun_does_not_write(self):
        with fixture() as tmp:
            p=pathlib.Path(tmp);catalog,state,_=self.publication(p)
            with patch.object(c,"previous",return_value=("a"*40,catalog,state)),patch.object(c,"api") as api:
                c.publish(p);api.assert_not_called()
    def test_changed_upstream_asset_blocks_before_write(self):
        with fixture() as tmp:
            p=pathlib.Path(tmp);_,_,plan=self.publication(p)
            plan["sources"]=[{"repository":c.UPSTREAM,"asset_id":123,"release":"SJ-new","filename":"bigram.sjlm","size":128,"digest":"sha256:"+"a"*64}]
            c.write(p/"publication-plan.json",plan)
            changed={"browser_download_url":f"https://github.com/{c.UPSTREAM}/releases/download/SJ-new/bigram.sjlm","name":"bigram.sjlm","size":128,"digest":"sha256:"+"b"*64}
            with patch.object(c,"api",return_value=changed) as api:
                with self.assertRaisesRegex(ValueError,"changed"):c.publish(p)
                self.assertEqual(api.call_count,1)
    def test_forbidden_write_fails_without_force_or_retry(self):
        self.publication_failure(403,1)
    def test_branch_race_rechecks_before_retry(self):
        self.publication_failure(422,3)
    def publication_failure(self,code,attempts):
        with fixture() as tmp:
            p=pathlib.Path(tmp);_,_,_=self.publication(p);writes=[]
            def api(path,method="GET",body=None):
                if method=="PATCH":
                    writes.append(body);raise urllib.error.HTTPError(path,code,"test",{},None)
                if "/git/commits/" in path:return {"tree":{"sha":"b"*40}}
                return {"sha":"c"*40}
            old={"format":2,"models":[],"revision":"old"}
            with patch.object(c,"previous",return_value=("a"*40,old,{})) as prior,patch.object(c,"api",side_effect=api):
                with self.assertRaises(urllib.error.HTTPError):c.publish(p)
                self.assertEqual(len(writes),attempts);self.assertEqual(prior.call_count,attempts)
                self.assertTrue(all(x["force"] is False for x in writes))
class MatrixContract(unittest.TestCase):
    def setUp(self):
        self.fixture=fixture();self.out=self.fixture.__enter__()
        self.addCleanup(self.fixture.__exit__,None,None,None)
        data=b"SJLM0001"+b"x"*120;sha=c.hashlib.sha256(data).hexdigest()
        (self.out/"assets").mkdir();(self.out/"assets"/sha).write_bytes(data)
        asset={"role":"bigram","repository":c.UPSTREAM,"release":"SJ-new-name","filename":"bigram.sjlm",
               "format_magic":"SJLM0001","size":len(data),"sha256":sha,"requires_assets":[]}
        self.model=c.model([asset],"Matrix fixture")
        self.plan={"source_commit":subprocess.check_output(["git","rev-parse","HEAD"],cwd=c.ROOT,text=True).strip(),
                   "profile":c.PROFILE,"candidates":[self.model],"dataset_sha256":c.filehash(c.ROOT/"scripts/model_catalog/evaluation.txt"),
                   "baseline":self.model["id"],"previous":{},"pending":[],"prereleases":[],"sources":[],"head":None}
        c.write(self.out/"plan.json",self.plan);self.calls=[]
        def native(exe,args,env,timeout):
            self.calls.append(args[0])
            if args[0]=="prepare":return {"usable":True,"generation":len(self.calls)}
            return {"state":"evaluated","sample_count":20,"chat":18,"formal":19}
        patcher=patch.object(c,"run_child",side_effect=native)
        self.native=patcher.start();self.addCleanup(patcher.stop)
    def probe(self,target="windows-x64",out=None):
        out=out or self.out;c.probe(out,pathlib.Path("native-checker.exe"),out/"data",target)
        return c.read(out/target/"results.json")[0]
    def cached(self):
        return next((self.out/"probe-cache/windows-x64").glob("*.json"))
    def test_independent_runners_assemble_both_architectures(self):
        for target in ("windows-x64","windows-x86"):
            runner=self.out/target.replace("windows","runner");runner.mkdir()
            shutil.copy2(self.out/"plan.json",runner/"plan.json")
            shutil.copytree(self.out/"assets",runner/"assets")
            self.probe(target,runner)
            shutil.copytree(runner/target,self.out/target)
        c.assemble(self.out)
        catalog=c.validate(c.read(self.out/"publication/MODEL-CATALOG-V2.json"))
        self.assertEqual({r["target"] for r in catalog["models"][0]["compatibility"]},{"windows-x64","windows-x86"})
        self.assertEqual(len(catalog["models"][0]["advisories"][0]["measurements"]),4)
        self.assertEqual(self.calls,["prepare","evaluate","prepare","evaluate"])
    def test_warm_accuracy_still_uses_fresh_native_prepare(self):
        first=self.probe();second=self.probe()
        self.assertEqual(self.calls,["prepare","evaluate","prepare"])
        self.assertNotEqual(first["technical"],second["technical"])
        self.assertEqual(first["evaluation"],second["evaluation"])
        summary=c.read(self.out/"windows-x64/summary.json")
        self.assertEqual((summary["native_prepared"],summary["accuracy_reused"],summary["accuracy_executed"]),(1,1,0))
    def test_cached_accuracy_cannot_override_failed_native_prepare(self):
        self.probe();self.native.side_effect=RuntimeError("native load rejected")
        result=self.probe()
        self.assertEqual(result["state"],"invalid");self.assertNotIn("evaluation",result)
        self.assertEqual(c.read(self.out/"windows-x64/summary.json")["accuracy_reused"],0)
    def test_accuracy_cache_checks_all_identity_fields(self):
        valid=self.probe();path=self.cached()
        for key,value in [("id","different"),("source_commit","0"*40),("target","windows-x86"),
                          ("dataset_sha256","0"*64),("profile_id","other"),("asset_hashes",["0"*64]),("state","invalid")]:
            with self.subTest(key=key):
                c.write(path,dict(valid,**{key:value}));before=self.calls.count("evaluate")
                self.probe();self.assertEqual(self.calls.count("evaluate"),before+1)
    def test_malformed_or_incomplete_accuracy_is_a_miss(self):
        valid=self.probe();path=self.cached()
        for value in [[],{"state":"usable"},dict(valid,evaluation=[]),dict(valid,evaluation={"state":"not_evaluated"}),
                      dict(valid,evaluation={"state":"evaluated","sample_count":20,"chat":21,"formal":19})]:
            with self.subTest(value=value):
                c.write(path,value);before=self.calls.count("evaluate")
                self.probe();self.assertEqual(self.calls.count("evaluate"),before+1)
        path.write_text("broken JSON",encoding="utf-8");before=self.calls.count("evaluate")
        self.probe();self.assertEqual(self.calls.count("evaluate"),before+1)
    def test_changed_asset_is_rejected_before_native_execution(self):
        asset=next((self.out/"assets").iterdir());asset.write_bytes(b"z"*128)
        with self.assertRaisesRegex(ValueError,"SHA-256"):self.probe()
        self.native.assert_not_called()
    def test_discovery_identity_and_dataset_are_bound_to_checkout(self):
        for key,value in [("source_commit","0"*40),("profile","different"),("dataset_sha256","0"*64),
                          ("candidates",[self.model,self.model])]:
            with self.subTest(key=key):
                c.write(self.out/"plan.json",dict(self.plan,**{key:value}))
                with self.assertRaises(ValueError):self.probe()
        self.native.assert_not_called()
    def test_assembly_rejects_mixed_runner_evidence(self):
        self.probe();valid=self.probe("windows-x86");path=self.out/"windows-x86/results.json"
        for key,value in [("source_commit","0"*40),("profile_id","other"),("asset_hashes",["0"*64]),
                          ("dataset_sha256","0"*64),("plan_sha256","0"*64),("target","windows-x64")]:
            with self.subTest(key=key):
                c.write(path,[dict(valid,**{key:value})])
                with self.assertRaisesRegex(ValueError,"identity|architecture"):c.assemble(self.out)
                self.assertFalse((self.out/"publication-plan.json").exists())
    def test_missing_duplicate_and_wrong_architecture_prevent_publication(self):
        self.probe()
        with self.assertRaisesRegex(ValueError,"architecture"):c.assemble(self.out)
        valid=self.probe("windows-x86");path=self.out/"windows-x86/results.json"
        for rows in [[valid,valid],[]]:
            c.write(path,rows)
            with self.assertRaisesRegex(ValueError,"architecture"):c.assemble(self.out)
        self.assertFalse((self.out/"publication-plan.json").exists())

if __name__=="__main__":unittest.main()
