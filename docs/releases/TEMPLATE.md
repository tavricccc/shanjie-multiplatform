# 版本說明樣板

升版 PR 依此新增 `RELEASE-NOTES-<版本>.md`，沒有內容的段落整段刪除。舊版說明保留發布時的名稱，不回頭修改。

用詞：對使用者寫「善解輸入法」，不寫「上游」或「原作者 BopoMola」；選項依介面上的名稱稱呼。

```markdown
# 輕羽注音 X.Y.Z-beta.N

日期：YYYY-MM-DD。一句話說明這版的重點。

輕羽注音是善解輸入法的非官方 Windows 移植，與善解輸入法及其作者無關；問題請回報到 [本專案](https://github.com/tavricccc/featherkey/issues)。

（測試版才需要這段）本版為測試版，想維持正式版的使用者可繼續使用 [X.Y.Z](https://github.com/tavricccc/featherkey/releases/tag/vX.Y.Z)。

## 新增功能

- **功能名稱**：做了什麼、預設開或關、在設定的哪裡。

## 效能與修正

- 

## 與善解輸入法不同之處

- 只列這版新增或改變的差異；完整清單在 UPSTREAM-CHANGES.md。

## 更新與資料

執行 `Featherkey-Windows-Setup.exe` 更新，個人詞典、學習資料、設定與已下載模型都會沿用。更新後登出再登入，或重新開機，讓已開啟的程式改用新版。

支援 x64 Windows 與 32 位元應用程式。
```

Changelog 每版一節，標題寫 `## X.Y.Z（Windows pre-release）` 或 `## X.Y.Z`，下一行連到上面的版本說明，再用三到五點摘要。
