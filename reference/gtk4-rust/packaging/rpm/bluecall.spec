# BlueCall - Bluetooth phone calls on the KDE desktop.
#
# Build with scripts/build-rpm.sh, which creates both source archives
# (the project itself and its vendored crates) and runs rpmbuild. The build is
# fully offline: every crate comes from Source1.

# The release profile in Cargo.toml strips debug information, so there is
# nothing to put into a debuginfo package.
%global debug_package %{nil}

# Run the test suite during the build with `--with check` (it needs a private
# D-Bus session and roughly doubles the build time).
%bcond check 0

Name:           bluecall
Version:        0.1.0
Release:        1%{?dist}
Summary:        Bluetooth phone calls from your Android phone on the desktop

# BlueCall itself is MIT. The remaining terms cover the Rust crates that are
# statically linked into the binary; LICENSE.dependencies lists each of them.
License:        MIT AND Apache-2.0 AND Unicode-3.0 AND Unlicense AND (MIT OR Apache-2.0) AND (Unlicense OR MIT) AND (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT)
Source0:        %{name}-%{version}.tar.gz
# Created by scripts/build-rpm.sh with `cargo vendor --locked --versioned-dirs`.
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  cargo >= 1.93
BuildRequires:  rust >= 1.93
BuildRequires:  gcc
# bindgen (PipeWire bindings) loads libclang at build time.
BuildRequires:  clang-libs
BuildRequires:  pkgconfig(gtk4) >= 4.14
BuildRequires:  pkgconfig(gtk4-layer-shell-0)
BuildRequires:  pkgconfig(libpipewire-0.3) >= 1.4
BuildRequires:  pkgconfig(libspa-0.2)
BuildRequires:  desktop-file-utils
%if %{with check}
BuildRequires:  dbus-daemon
%endif

# Library dependencies (GTK 4, gtk4-layer-shell, libpipewire) are generated
# automatically. These are the services BlueCall talks to at run time; it
# uses the system's own copies and never bundles or replaces them.
Requires:       bluez
Requires:       bluez-obexd
# org.pipewire.Telephony (native HFP backend) first shipped in PipeWire 1.4.
Requires:       pipewire >= 1.4
Requires:       wireplumber
Requires:       hicolor-icon-theme
# Reduced-motion preference; BlueCall works without it.
Recommends:     xdg-desktop-portal

%description
BlueCall lets you answer, decline and place phone calls on your laptop
through an Android phone paired over standard Bluetooth. A small floating
call controller appears in the corner of the screen when the phone rings; a
dialer with keypad, call history and contacts opens from the system tray.

It uses the Hands-Free Profile through PipeWire's native telephony service
and the Phone Book Access Profile through BlueZ obexd. There is no Android
app, no KDE Connect, no network connection, no account and no cloud service:
everything stays between the laptop and the phone.

%prep
%autosetup -n %{name}-%{version} -a 1
mkdir -p .cargo
cat > .cargo/config.toml <<'EOF'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"

[net]
offline = true
EOF

%build
# The profile in Cargo.toml is used unchanged, so the packaged binary is the
# configuration the test suite and the release checks were run against. The
# simulation code (`--features sim`) is never part of this build.
export CARGO_HOME="$PWD/.cargo-home"
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked --offline %{?_smp_mflags}

%install
install -Dpm0755 target/release/bluecall %{buildroot}%{_bindir}/bluecall
install -Dpm0755 packaging/bluecall-diagnose %{buildroot}%{_bindir}/bluecall-diagnose
install -Dpm0644 packaging/bluecall.desktop \
    %{buildroot}%{_datadir}/applications/bluecall.desktop
install -Dpm0644 packaging/bluecall-autostart.desktop \
    %{buildroot}%{_sysconfdir}/xdg/autostart/bluecall.desktop
install -Dpm0644 packaging/icons/bluecall.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/bluecall.svg
install -Dpm0644 packaging/icons/bluecall-attention.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/bluecall-attention.svg
install -Dpm0644 packaging/defaults/settings.json \
    %{buildroot}%{_sysconfdir}/bluecall/settings.json

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/bluecall.desktop
desktop-file-validate %{buildroot}%{_sysconfdir}/xdg/autostart/bluecall.desktop
# The packaged binary must not contain the development simulator.
if %{buildroot}%{_bindir}/bluecall --simulate incoming 2>/dev/null; then
    echo "the release binary accepts the development simulation mode" >&2
    exit 1
fi
%if %{with check}
export CARGO_HOME="$PWD/.cargo-home"
export CARGO_TARGET_DIR="$PWD/target"
dbus-run-session -- cargo test --locked --offline %{?_smp_mflags}
%endif

%files
%defattr(-,root,root,-)
%license LICENSE LICENSE.dependencies
%doc README.md docs
%{_bindir}/bluecall
%{_bindir}/bluecall-diagnose
%{_datadir}/applications/bluecall.desktop
%{_datadir}/icons/hicolor/scalable/apps/bluecall.svg
%{_datadir}/icons/hicolor/scalable/apps/bluecall-attention.svg
%dir %{_sysconfdir}/bluecall
%config(noreplace) %{_sysconfdir}/bluecall/settings.json
%config(noreplace) %{_sysconfdir}/xdg/autostart/bluecall.desktop

%changelog
* Wed Dec 16 2026 The BlueCall authors - 0.1.0-1
- Initial package
