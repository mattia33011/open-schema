
## Install

**macOS** (Apple Silicon and Intel) and **Linux** (x86_64), in a terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/mattia33011/open-schema/main/install.sh | sh
```

**Windows**, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/mattia33011/open-schema/main/install.ps1 | iex
```

They install the latest version without administrator rights. Read them first if you like:
[install.sh](https://github.com/mattia33011/open-schema/blob/main/install.sh),
[install.ps1](https://github.com/mattia33011/open-schema/blob/main/install.ps1).

Or download a file:

| System | File |
| --- | --- |
| macOS, Apple Silicon and Intel | `OpenSchema_*_universal.dmg` |
| Windows 10/11, 64 bit | `OpenSchema_*_x64-setup.exe` |
| Debian, Ubuntu | `OpenSchema_*_amd64.deb` |
| Fedora, openSUSE | `OpenSchema-*.x86_64.rpm` |
| Other Linux | `OpenSchema_*_amd64.AppImage` |

The other files are for the automatic update and the install scripts.

The installers are not signed with a paid developer certificate, so the system says it can't check them. It
does not mean that something was found: the code is public, and these files are built from it by GitHub.

- **macOS**, only for the `.dmg`: open the app once, then System Settings → Privacy & Security → **Open Anyway**.
- **Windows**: **More info** → **Run anyway**.
