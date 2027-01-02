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

Later I made clearing safer: before it deletes, DiskPier saves a list of what the preview showed
and checks each file against it. I compared the code from just before that with the current one,
in turn and while little else was running:

| What | Before | After |
| --- | ---: | ---: |
| Preview of the made-up `node_modules`, 6 times | 136 and 148 ms | 140 and 157 ms |
| The same with ten more websites in the project | 133 and 146 ms | 132 and 144 ms |
| The same after removing those ten | 131 and 144 ms | 130 and 143 ms |
| Clearing 30,000 small files, 9 times | 2.2 to 3.5 s | 2.1 to 3.6 s |
| Most memory used by that clearing | 11.2 to 12.5 MB | 12.0 to 12.2 MB |
| Labels of the whole drive, 3 times | 4.8 to 5.8 s | 5.1 to 5.2 s |

Each preview number is the median of six, and there were two rounds. The first preview after
making the files took 0.3 to 0.9 seconds in both.

After that I made DiskPier notice files that are replaced or edited with the old dates, and ask every
Git project around a folder. This time more was running on the PC:

| What | Before | After |
| --- | ---: | ---: |
| Preview of the made-up `node_modules`, 6 times | 145 and 148 ms | 169 and 169 ms |
| The same with ten more websites in the project | 141 and 139 ms | 166 and 161 ms |
| The same after removing those ten | 140 and 140 ms | 160 and 160 ms |
| Clearing 30,000 small files, 6 times | 2.1 to 3.3 s | 4.0 to 6.3 s |
| Most memory used by previews and clearing | 12.6 MB | 16.3 MB |
| Finishing it with about 25,000 files left, twice | 3.7 and 7.8 s | 8.3 and 9.5 s |

About half of what the preview takes longer is one more question for Git: whether the files of the
project are where DiskPier looks. Clearing takes longer because Windows writes out each file and looks
it up in the journal before it goes. Three Git projects around a cache of 30,000 files took 1.5 seconds,
as one did, because DiskPier asks them at the same time.

Counting each file when its last name goes made no difference that I could measure:

| What | Before | After |
| --- | ---: | ---: |
| Preview of the made-up `node_modules`, 6 times | 165 ms | 163 ms |
| The same with ten more websites in the project | 162 ms | 162 ms |
| The same after removing those ten | 160 ms | 160 ms |
| Clearing 30,000 small files, 3 times | 3.9 to 4.1 s | 3.9 to 4.2 s |
| Clearing 30,000 names of 20,100 files, twice | 4.8 and 5.2 s | 4.5 and 5.2 s |
| Most memory used by previews and clearing | 23.0 to 23.7 MB | 22.7 to 23.7 MB |
| Finishing it with about 26,000 files left | 7.2 s | 6.8 s |

Most of that memory is for files with several names. The saved list needs 40 bytes for each file or
folder, 8 more than before, so about 1.2 MB for 30,000.

## Measure it yourself

`cargo bench -p diskpier-clean` makes the websites from the second table in a temporary folder and
times the preview. **Ask** answers "when did I last scan" with the number of files and the seconds. For
memory, look at **DiskPier** on the **Processes** page of Task Manager.
