
## Install

**macOS**, in the Terminal (Apple Silicon and Intel):

```sh
curl -fsSL https://raw.githubusercontent.com/mattia33011/open-schema/main/install.sh | sh
```

It puts OpenSchema in Applications, and macOS shows no warning. [Read the script](https://github.com/mattia33011/open-schema/blob/main/install.sh).

Or download a file:

| System | File |
| --- | --- |
| macOS, Apple Silicon and Intel | `OpenSchema_*_universal.dmg` |
| Windows 10/11, 64 bit | `OpenSchema_*_x64-setup.exe` |
| Debian, Ubuntu | `OpenSchema_*_amd64.deb` |
| Fedora, openSUSE | `OpenSchema-*.x86_64.rpm` |
| Other Linux | `OpenSchema_*_amd64.AppImage` |

The other files are for the automatic update.

The installers are not signed with a paid developer certificate, so the system says it can't check them. It
does not mean that something was found: the code is public, and these files are built from it by GitHub.

- **macOS**, only for the `.dmg`: open the app once, then System Settings → Privacy & Security → **Open Anyway**.
- **Windows**: **More info** → **Run anyway**.
