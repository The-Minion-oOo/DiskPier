# Install

There's no release yet. Until then you can build DiskPier yourself, which takes a
few minutes once the tools are installed.

1. Install the tools listed in [Development](DEVELOPMENT.md).
2. Get the code and build it.

   ```powershell
   git clone https://github.com/The-Minion-oOo/DiskPier.git
   cd DiskPier
   cargo tauri build
   ```

3. Run the installer in `target\release\bundle\nsis`. It installs for your Windows
   user and doesn't ask for administrator rights.

The installer isn't signed. Windows may warn about an unknown publisher if the file
came from another PC.

## Uninstall

Remove DiskPier in **Settings > Apps > Installed apps**. Choose to delete the app
data as well if you don't want to keep your scans and settings. [Privacy](../PRIVACY.md)
says where they are.
