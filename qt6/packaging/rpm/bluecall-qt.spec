Name:           bluecall-qt-preview
Version:        0.1.0
Release:        1%{?dist}
Summary:        BlueCall Qt Quick migration preview
License:        MIT
BuildArch:      x86_64
Source0:        bluecall-qt-%{version}.tar.gz

BuildRequires:  cmake
BuildRequires:  gcc-c++
BuildRequires:  cargo >= 1.93
BuildRequires:  rust >= 1.93
BuildRequires:  clang
BuildRequires:  pipewire-devel >= 1.4
BuildRequires:  qt6-qtbase-devel >= 6.5
BuildRequires:  qt6-qtdeclarative-devel >= 6.5
BuildRequires:  qt6-qtquickcontrols2-devel >= 6.5
BuildRequires:  python3
Requires:       qt6-qtbase-gui >= 6.5
Requires:       qt6-qtdeclarative >= 6.5
Requires:       qt6-qtquickcontrols2 >= 6.5
Requires:       bluez
Requires:       bluez-obexd
Requires:       pipewire >= 1.4
Requires:       wireplumber

%description
A Qt Quick migration preview for BlueCall. The in-process Rust backend
reuses the preserved Bluetooth, HFP, PipeWire, PBAP and call-state actors.
The Qt migration has not passed feature-parity or KDE compositor acceptance
tests; retain the GTK BlueCall package until the migration is validated.

%prep
%autosetup -n bluecall-qt-%{version}

%build
cmake -S qt6 -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=%{_prefix} -DCMAKE_INSTALL_SYSCONFDIR=%{_sysconfdir}
cmake --build build --parallel %{?_smp_build_ncpus}

%install
DESTDIR=%{buildroot} cmake --install build

%files
%license %{_datadir}/licenses/bluecall-qt-preview/LICENSE
%{_bindir}/bluecall-qt
%{_bindir}/bluecall
%{_datadir}/applications/bluecall-qt.desktop
/etc/xdg/autostart/bluecall-qt.desktop
%{_datadir}/icons/hicolor/scalable/apps/bluecall.svg
%{_datadir}/metainfo/bluecall-qt.metainfo.xml

%changelog
* Wed Dec 16 2026 BlueCall Migration Contributors - 0.1.0-1
- Add Qt Quick migration preview with an in-process reused Rust backend.
