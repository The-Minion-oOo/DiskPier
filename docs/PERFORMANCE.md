# Performance

I measured a release build on my own PC on January 1, 2027, with its data in a separate folder.
Other programs were open, but nothing was building. On this page MB means 1,000,000 bytes. The
app itself counts like File Explorer, where 1 GB is 1024 x 1024 x 1024 bytes.

| What | Result |
| --- | ---: |
| A whole scan of 5.0 million files in 985,000 folders | 19 s |
| Memory with the window open | 112 MB |
| Memory by the clock, with the window closed | 5.1 MB |
| Memory of the scan, while it runs | 230 MB at most |
| Processor time while the window is open and idle, in 10 seconds | 0.0 s |
| Installer | 3.0 MB |
| Installed | 13 MB |
| One saved scan | 0.5 MB |

The PC has an AMD Ryzen 7 9800X3D, an NVMe SSD and Windows 11. An older PC, a hard disk or a
busy virus scanner takes longer.

## How I measured

- **Scan:** the middle one of three in a row, on a drive with 1.2 TB in use. They took 18.5,
  18.6 and 19.1 seconds, from the click until the new numbers are saved. That includes reading
  the folders, asking Git and working out the labels. While a big build was running, the same
  scan took 50 seconds, because it gives way to other programs on purpose.
- **Memory:** the middle of five readings of the private working set, added up for DiskPier
  and the WebView2 processes it started. The window showed the first page after a scan.
- **By the clock:** the same, nine seconds after closing the window. DiskPier closes
  WebView2 with the window, so only one small process stays.

`last-scan-C.json`, the file for the window, was 5.6 MB for this drive. DiskPier replaces it
with each scan. The smaller files in `history` are the ones it compares with.

## Before and after

I compared the code from before the last round of work with the current one, in turn on the same
drive. These are the middle values, in a release build:

| What | Before | After |
| --- | ---: | ---: |
| Scan and labels of the whole drive, 6 times each | 25.7 s | 20.9 s |
| Preview of a made-up `node_modules` with 300 packages, 9 times each | 245 ms | 145 ms |
| The same with ten more websites in the project | 388 ms | 134 ms |
| The same after removing those ten | 238 ms | 135 ms |

The single scans varied a lot: 24.6 to 39.8 seconds before, and 17.3 to 25.9 after. The preview
asks Windows for the running programs once and no longer reads the websites next to the chosen
folder. The labels come faster because DiskPier asks Git once for all folders of a project.

## Measure it yourself

`cargo bench -p diskpier-clean` makes the websites from the second table in a temporary folder and
times the preview. **Ask** answers "when did I last scan" with the number of files and the seconds. For
memory, look at **DiskPier** on the **Processes** page of Task Manager.
