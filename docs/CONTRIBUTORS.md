# 關於頁的貢獻者資料

關於頁只顯示一排頭像。維護者排在第一位，其他人依 GitHub 提交數由多到少排列，善解輸入法的作者也照這個規則排序，並帶「原作者」標示（讀屏會念出來）。頭像不能點，也不會跳出卡片；頁面不連網，只顯示安裝包內附的圖片。

名單只列人類帳號：GitHub 帳號類型必須是 `User`，並排除 `[bot]` 與已知的自動化帳號（GitHub、Claude、Codex 等）。提交數依 GitHub Contributors API 的統計，不另計共同作者或 PR 數。

Release 建置（Actions 的 `release-pipeline.ps1 -Phase Build` 與本機 RELEASE）會呼叫 `scripts/update-contributors.ps1`，向 GitHub API 重新計算名單與提交數，把 JSON 與頭像寫到 ignored 的 `build/generated/contributors/`，再以 `ContributorsDir` 交給設定程式建置。新帳號會自動下載頭像並使用 GitHub 名稱；已知帳號沿用快照中的名稱、頭像、`role` 與 `maintainer`。API 失敗時 Release 建置失敗，不改用舊名單。

其他建置使用 `ui/Assets/contributors.json` 與 `ui/Assets/Contributors/` 的快照，不連網。新貢獻者需要角色、名稱更正或改由他人擔任維護者時，才手動更新快照；`VisualVerifier` 的 `about-models`／`contributors` 項目檢查排序、維護者置頂、原作者標示、排除自動化帳號與每張頭像從本機載入。
