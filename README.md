# Bedrock Manager

Bedrock Manager is a native GNOME launcher for **Minecraft Bedrock for Windows**. Link the Microsoft Store account that owns the game, install a Stable or Preview build, and launch it from the same window. The interface is written in Rust with GTK 4 and libadwaita.

![Bedrock Manager showing the game card, Game Tools, account and installation settings, and Activity.](docs/screenshots/launcher.png)

## Where this project comes from

Bedrock Manager is an independently maintained derivative of [Wyze3306/BedrockOnLinux](https://github.com/Wyze3306/BedrockOnLinux). The starting point for the port was [upstream revision 8ed2e52](https://github.com/Wyze3306/BedrockOnLinux/tree/8ed2e52b03e47b5bed531e3b418102c282efcefd). The launcher interface and local engine were rewritten in Rust. This GNOME edition keeps upstream’s approach to acquiring the licensed game and running its Windows build on Linux.

The Rust launcher manages accounts, versions, content imports, backups and desktop integration. **Xodus** handles Store sign-in and licensed downloads. **UMU** starts the **GDK-Proton** compatibility environment used to run the game. The launcher downloads pinned runtime components and verifies their SHA-256 hashes. Python 3 is required by the UMU runtime.

## Install on Arch Linux

The target platform is **x86-64 Linux** with a graphical session and a working Vulkan driver for your GPU. You will need a Microsoft account that owns Minecraft for Windows, an internet connection, and disk space for the game and compatibility runtime.

From the project directory, install the build and runtime dependencies and run the installer:

```sh
sudo pacman -S --needed base-devel rust gtk4 libadwaita webkit2gtk-4.1 python curl tar
./install.sh
```

If Rust is already managed by rustup, keep your stable toolchain and omit the `rust` package from the command. Run `./install.sh` as your regular user. It compiles the locked release build and installs the executable, desktop entry and scalable icon for your account. Open **Bedrock Manager** from the app menu. To update the launcher, run the installer again from the updated source tree.

## First launch

1. Expand **Manage Minecraft → Accounts** and select **Link** beside **Microsoft Store**. For friends, servers and Realms, also select **Sign In** beside **Xbox**. Activity displays the code to enter in your browser. Closing the launcher cancels a pending Xbox sign-in.
2. Expand **Installation**, choose **Stable** or **Preview**, and select **Install**. Leave the version on **Latest**, or use **Refresh** beside **Version Catalog** to choose a specific build. The first installation also prepares the compatibility runtime.
3. Select **Play** next to the active version. **Activity** shows the current operation or its result. Expand **Technical Details** for logs.

## Day-to-day use

| To… | Open… |
| --- | --- |
| Switch builds or free disk space | **Installation → Installed Versions → View**. Each entry shows its edition, version and size. **Use** activates an installed build. **Remove** asks for confirmation. |
| Import a world, pack, template or skin | **Game Tools → Worlds and Packs → Import**. You can select multiple files. |
| Start Minecraft directly from the app menu | **Game Tools → Game Shortcut → Create**. The shortcut launches the active build. |
| Check your environment | **Installation → Diagnostics → Check**. Install the optional Arch package `vulkan-tools` for the Vulkan report. |

## Game data and backups

By default, launcher data lives in `~/.local/share/bedrock-manager/native/`. A custom `XDG_DATA_HOME` changes the base directory.

| Path under the data directory | Contents |
| --- | --- |
| `games/release/` and `games/preview/` | A separate directory per installed build |
| `compat/pfx/` | Shared Wine prefix, including worlds and imported content |
| `runtime/` | Managed compatibility components |
| `backups/` | World backups created by the launcher |

Switching between two versions of the same edition backs up existing worlds. Removing the active build also backs up its worlds and clears the active selection. Removing a build deletes its game files and keeps the shared prefix. If another build is installed, select **Use** to make it active.

## Development

```sh
cargo test --locked
cargo run --locked
cargo run --locked -- --engine versions --installed
cargo run --locked -- --engine doctor
```

The GTK interface lives in `src/main.rs`, `src/activity.rs` and `src/versions.rs`. The same executable runs longer operations in a child process via `--engine`. The implementation is in `src/native/`.

## License and credits

The launcher is distributed under the [MIT license](LICENSE), retaining the original BedrockOnLinux contributors’ copyright notice. The separately downloaded runtime components retain their respective licenses. Minecraft is a trademark of Mojang Synergies AB. This independent project is unaffiliated with Mojang, Microsoft and the GNOME Project. Game files are obtained from Microsoft using your account.
