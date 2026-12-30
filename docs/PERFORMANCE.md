# Performance

I measured the installed app on my own PC on December 30, 2026. Other programs were
running, so these are normal numbers and not the best ones. MB means 1,000,000 bytes.

| What | Result |
| --- | ---: |
| Reading 4.9 million files in 954,000 folders | 26 s |
| Memory with the window open | 100 MB |
| Memory by the clock, with the window closed | 4.5 MB |
| Memory of the scan, while it runs | 231 MB at most |
| Installer | 2.3 MB |
| Installed | 10 MB |
| One saved scan | 0.5 MB |

The PC has an AMD Ryzen 7 9800X3D, an NVMe SSD and Windows 11. An older PC, a hard disk or a
busy virus scanner takes longer.

## How I measured

- **Scan:** the middle one of three in a row, on a drive with 1.2 TB in use. They took 13,
  26 and 44 seconds. The first was the slowest, while other programs used most of the
  processor. The scan gives way to them on purpose.
  Right after a long build, when Windows had to read the file list from the drive again, one
  scan took 95 seconds.
- **Memory:** the middle of five readings of the private working set, added up for DiskPier
  and the WebView2 processes it started. The window showed the first page after a scan.
- **By the clock:** the same, eight seconds or more after closing the window. DiskPier closes
  WebView2 with the window, so only one small process stays.

`last-scan-C.json`, the file for the window, was 5.5 MB for this drive. DiskPier replaces it
with each scan. The smaller files in `history` are the ones it compares with.

## Measure it yourself

**Ask** answers "when did I last scan" with the number of files and the seconds. For
memory, look at **DiskPier** on the **Processes** page of Task Manager.
