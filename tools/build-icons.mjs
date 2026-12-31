// Builds the PNG and ICO files in src-tauri/icons from the SVG drawings next to them.
// The ICO has the simpler drawing up to 32 px. Usage: node tools/build-icons.mjs
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const icons = fileURLToPath(new URL("../src-tauri/icons/", import.meta.url));
const out = mkdtempSync(join(tmpdir(), "diskpier-icons-"));
const file = (name, size) => join(out, name, `${size}x${size}.png`);
const draw = (name, sizes) => execFileSync("cargo", ["tauri", "icon", join(icons, `${name}.svg`), "--png", sizes.join(","), "--output", join(out, name)], { stdio: ["ignore", "ignore", "inherit"] });

try {
  draw("icon", [48, 64, 128, 256, 512]);
  draw("icon-small", [16, 20, 24, 32]);
  draw("tray-light", [32]);
  draw("tray-dark", [32]);

  // Tauri uses the first picture for the window, so 32 px comes first.
  const images = [...[32, 16, 20, 24].map((size) => ["icon-small", size]), ...[48, 64, 256].map((size) => ["icon", size])].map(([name, size]) => ({ size, data: readFileSync(file(name, size)) }));
  const header = Buffer.alloc(6 + 16 * images.length);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(images.length, 4);
  let offset = header.length;
  images.forEach(({ size, data }, i) => {
    const entry = 6 + 16 * i;
    header[entry] = header[entry + 1] = size % 256;
    header.writeUInt16LE(1, entry + 4);
    header.writeUInt16LE(32, entry + 6);
    header.writeUInt32LE(data.length, entry + 8);
    header.writeUInt32LE(offset, entry + 12);
    offset += data.length;
  });
  writeFileSync(join(icons, "icon.ico"), Buffer.concat([header, ...images.map(({ data }) => data)]));

  copyFileSync(file("icon-small", 32), join(icons, "32x32.png"));
  copyFileSync(file("icon", 128), join(icons, "128x128.png"));
  copyFileSync(file("icon", 256), join(icons, "128x128@2x.png"));
  copyFileSync(file("icon", 512), join(icons, "icon.png"));
  copyFileSync(file("tray-light", 32), join(icons, "tray-light.png"));
  copyFileSync(file("tray-dark", 32), join(icons, "tray-dark.png"));
} finally {
  rmSync(out, { recursive: true, force: true });
}
