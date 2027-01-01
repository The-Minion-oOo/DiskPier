# Privacy

DiskPier collects no analytics, telemetry or crash reports. It has no account,
and I run no backend for it. The only thing DiskPier itself goes online for is a
newer version of itself.

- A scan reads names, sizes and dates. To tell what can be rebuilt, DiskPier
  also opens a few small marker files, such as `CACHEDIR.TAG`, `package.json`,
  lock files and parts of `.git`. It doesn't open your documents, pictures or
  conversations.
- When you preview or clear a folder, DiskPier looks at the programs that are running, to see
  if one of them uses it. It reads where each program is and how it was started. For tools
  such as Node, Python and Java it also reads the folder they work in, which takes a look into
  the memory of that one program. A start command can hold passwords, so all of this stays in
  memory until the check is over. It is never saved, shown or sent. Only the name and place of
  a program that is in the way appear in the window.
- DiskPier asks Git on your PC which files in a build folder or download cache belong to a
  project. That doesn't go online.
- DiskPier saves its data in `%LOCALAPPDATA%\DiskPierData`: the last scan of
  each drive, older scans to compare with, your settings, and when you cleared how
  much. The scans hold folder names, and the last one also holds the names of files of yours that
  lie in a build folder, because those would stay. While a folder is being cleared, a note holds
  its path, and a list holds a number for each file that may go, without names. Treat that folder as
  private.
- If your settings can't be read any more, DiskPier starts with new ones and keeps the old
  file as `settings-damaged.json`.
- The Ask page answers with fixed rules on your PC. No AI model is involved and
  your questions aren't saved.
- Notifications go to Windows on this PC. They can hold the name of a project,
  and Windows may keep them in Notification Center or show them on the lock
  screen.
- When you open the window, DiskPier downloads `latest.json` from the latest release on
  GitHub, unless it has done so in the last 24 hours. If a check fails, the next one comes after
  an hour at the earliest, when you open the window again. **Check for updates** always asks at
  once. The request names DiskPier and its version, as in `DiskPier/0.1.0`, and GitHub sees
  your IP address, as with any download. There is no number that stands for you or your PC,
  and nothing about your files. With **Look for updates** turned off in Settings, DiskPier
  asks only when you choose **Check for updates**.
- A copy of DiskPier can look for updates only if it was built with a public update key. The
  releases will have mine. There is none in the source code yet, so a copy that you build from it
  never goes online for updates. If you put in a key, it does.
- DiskPier downloads an installer from GitHub only after you choose **Update**, with the
  same request. It runs it only if the signature fits the key built into DiskPier. The
  installer lies in your temporary folder until DiskPier starts again. Until then, DiskPier keeps
  its version, size, time and checksum, and it removes only the installer that fits them.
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
