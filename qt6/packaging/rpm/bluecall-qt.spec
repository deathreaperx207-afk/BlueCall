Name:           bluecall-qt-preview
Version:        0.1.0
Release:        1%{?dist}
Summary:        BlueCall Qt Quick migration preview
License:        MIT
BuildArch:      x86_64
Source0:        bluecall-qt-%{version}.tar.gz

BuildRequires:  cmake
BuildRequires:  gcc-c++
BuildRequires:  qt6-qtbase-devel >= 6.5
BuildRequires:  qt6-qtdeclarative-devel >= 6.5
BuildRequires:  qt6-qtquickcontrols2-devel >= 6.5
BuildRequires:  python3
Requires:       qt6-qtbase-gui >= 6.5
Requires:       qt6-qtdeclarative >= 6.5
Requires:       qt6-qtquickcontrols2 >= 6.5

%description
A Qt Quick user-interface migration preview for BlueCall. This package is
not a functional dialer and does not connect to Bluetooth, telephony, or
PipeWire. Install only for UI development; retain the GTK BlueCall package
for real call functionality.

%prep
%autosetup -n bluecall-qt-%{version}

%build
%cmake -DCMAKE_BUILD_TYPE=Release
%cmake_build

%install
%cmake_install

%files
%license %{_datadir}/licenses/bluecall-qt-preview/LICENSE
%{_bindir}/bluecall-qt
%{_datadir}/applications/bluecall-qt.desktop
%{_datadir}/icons/hicolor/scalable/apps/bluecall.svg
%{_datadir}/metainfo/bluecall-qt.metainfo.xml

%changelog
* Tue Dec 16 2026 BlueCall Migration Contributors - 0.1.0-1
- Add explicitly non-functional Qt Quick migration preview.
