# 關於頁的貢獻者資料

關於頁只顯示一排頭像。維護者排在第一位，其他人依 GitHub 提交數由多到少排列，善解輸入法的作者也照這個規則排序，並帶「原作者」標示（讀屏會念出來）。頭像不能點，也不會跳出卡片；頁面不連網，只顯示安裝包內附的圖片。

名單只列人類帳號：GitHub 帳號類型必須是 `User`，並排除 `[bot]` 與已知的自動化帳號（GitHub、Claude、Codex 等）。提交數依 GitHub Contributors API 的統計，不另計共同作者或 PR 數。

資料快照在 `ui/Assets/contributors.json`，內容有擷取日期、對應的 repository commit、帳號、名稱、提交數、`role`、`maintainer`，以及頭像檔與來源網址；頭像檔放在 `ui/Assets/Contributors/`。

更新名單：

1. 用 `gh api 'repositories/1418506561/contributors?per_page=100' --paginate` 取得帳號與提交數。
2. 更新 JSON 的日期、commit、提交數與名單。新帳號要從 `avatarSource` 下載頭像，並在 JSON 記下檔名。
3. `VisualVerifier` 的 `about-models`／`contributors` 項目會檢查排序、維護者置頂、原作者標示、排除自動化帳號，以及每張頭像是否從本機載入。

目前的快照是 2026-12-03 擷取，對應 `a3115432ede1352609e24512301692ef1657fb57`。
