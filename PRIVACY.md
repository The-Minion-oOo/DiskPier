# Privacy

DiskPier collects no analytics, telemetry or crash reports. It has no account,
and I run no backend for it. The only thing DiskPier itself goes online for is a
newer version of itself.

- A scan reads names, sizes and dates. To tell what can be rebuilt, DiskPier
  also opens a few small marker files, such as `CACHEDIR.TAG`, `package.json`,
  lock files and parts of `.git`. It doesn't open your documents, pictures or
  conversations.
- DiskPier saves its data in `%LOCALAPPDATA%\DiskPierData`: the last scan of
  each drive, older scans to compare with, your settings and what you cleared
  before. The scans hold folder names, so treat that folder as private.
- The Ask page answers with fixed rules on your PC. No AI model is involved and
  your questions aren't saved.
- Notifications go to Windows on this PC. They can hold the name of a project,
  and Windows may keep them in Notification Center or show them on the lock
  screen.
- When you open the window, DiskPier asks GitHub for the number of the latest
  release, at most once every 24 hours. It also asks when you choose **Check for
  updates**. GitHub receives your IP address and DiskPier's version, and nothing
  about your files. Turn off **Look for updates** in Settings to check only when
  you ask.
- DiskPier downloads an installer from GitHub only after you choose **Update**. It
  runs it only if the signature fits the key built into DiskPier.
- **Open the project page** and **What's new** open GitHub in your browser.
  Nothing about you or your files is added to the address.
- The window uses Microsoft's WebView2 Runtime, which keeps its own files in
  `%LOCALAPPDATA%\io.github.theminionooo.diskpier`. WebView2 can contact
  Microsoft for services such as runtime updates. The installer can download
  WebView2 from Microsoft if it is missing.

To remove everything, uninstall DiskPier from Windows Settings and choose to
delete its app data. If a crash left a folder half cleared, the uninstaller
keeps `%LOCALAPPDATA%\DiskPierData\clearing`, because your own files may be
in it.
