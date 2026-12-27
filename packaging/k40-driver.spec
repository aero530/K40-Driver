# Build with vendored crates (no network): rpmbuild --with vendor
# This needs Source1, made at the top of the source tree with
#   cargo vendor --locked vendor && tar -czf k40-driver-%%{version}-vendor.tar.gz vendor
# Without it cargo downloads the crates listed in Cargo.lock during the build.
# (mock and COPR need networking enabled for that.)
%bcond vendor 0

# The C++ that cxx-qt generates is compiled by gcc and linked with lld, which
# cannot read gcc's LTO objects.
%global _lto_cflags %{nil}

# ld.bfd fails to link the Qt application, so use lld.
%global k40_rustflags -Clinker=clang -Clink-arg=-fuse-ld=lld -Clink-arg=-Wl,--build-id -Clink-arg=-Wl,-z,relro,-z,now -Cdebuginfo=2 -Cstrip=none

Name:           k40-driver
Version:        0.1.1
Release:        1%{?dist}
Summary:        Userspace driver for the Huion Keydial Remote K40

# The project's own license. The binaries statically link Rust crates under
# their own licenses; list those here too before submitting to Fedora.
License:        MIT OR Apache-2.0
URL:            https://github.com/aero530/K40-Driver
Source0:        %{name}-%{version}.tar.gz
%if %{with vendor}
Source1:        %{name}-%{version}-vendor.tar.gz
%endif

ExclusiveArch:  x86_64 aarch64

BuildRequires:  rust
BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  clang
BuildRequires:  lld
BuildRequires:  cmake
BuildRequires:  pkgconf
BuildRequires:  systemd-devel
BuildRequires:  systemd-rpm-macros
BuildRequires:  dbus-devel
BuildRequires:  qt6-qtbase-devel
BuildRequires:  qt6-qtdeclarative-devel
BuildRequires:  desktop-file-utils
BuildRequires:  appstream

%{?systemd_requires}
Requires:       systemd-udev
Requires(post): systemd-udev
Requires(post): kmod
Recommends:     bluez
Recommends:     kf6-qqc2-desktop-style

%description
Driver for the Huion Keydial Remote K40, a shortcut remote with eight keys,
two dials, two preset buttons and a screen showing key labels. It works over
USB and Bluetooth; the 2.4 GHz dongle is not supported.

The package contains the k40d daemon (run as a user service), the k40ctl
command line tool and the k40-config graphical configuration application.

This is an independent project, not affiliated with Huion.

%prep
%autosetup
%if %{with vendor}
tar -xzf %{SOURCE1}
mkdir -p .cargo
cat > .cargo/config.toml <<'EOF'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
EOF
%endif

%build
export RUSTFLAGS='%{k40_rustflags}'
cargo build --release --locked %{?with_vendor:--offline} %{?_smp_mflags} --workspace

%install
install -Dpm0755 -t %{buildroot}%{_bindir} \
    target/release/k40d target/release/k40ctl target/release/k40-config
install -Dpm0644 -t %{buildroot}%{_udevrulesdir} data/70-k40.rules
install -Dpm0644 -t %{buildroot}%{_userunitdir} data/k40d.service
install -Dpm0644 -t %{buildroot}%{_datadir}/applications data/org.k40.K40Config.desktop
install -Dpm0644 -t %{buildroot}%{_datadir}/icons/hicolor/scalable/apps data/org.k40.K40Config.svg
install -Dpm0644 -t %{buildroot}%{_metainfodir} data/org.k40.K40Config.metainfo.xml

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/org.k40.K40Config.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/org.k40.K40Config.metainfo.xml
export RUSTFLAGS='%{k40_rustflags}'
cargo test --release --locked %{?with_vendor:--offline} -p k40-proto -p k40d -p k40ctl
# The logic of the configuration application, without Qt.
cargo test --release --locked %{?with_vendor:--offline} -p k40-config --no-default-features

%post
%systemd_user_post k40d.service
# Apply the rules to what is already there, so that no restart or replugging is
# needed. At boot, udev applies them to /dev/uinput before the module is loaded.
udevadm control --reload >/dev/null 2>&1 || :
modprobe uinput >/dev/null 2>&1 || :
udevadm trigger --subsystem-match=misc --sysname-match=uinput >/dev/null 2>&1 || :
udevadm trigger --subsystem-match=usb --attr-match=idVendor=256c --attr-match=idProduct=2002 >/dev/null 2>&1 || :
udevadm trigger --subsystem-match=hidraw --subsystem-match=input >/dev/null 2>&1 || :

%preun
%systemd_user_preun k40d.service

%postun
%systemd_user_postun_with_restart k40d.service

%files
%license LICENSE-MIT LICENSE-APACHE
%doc README.md docs/protocol.md docs/protocol-static.md
%{_bindir}/k40d
%{_bindir}/k40ctl
%{_bindir}/k40-config
%{_udevrulesdir}/70-k40.rules
%{_userunitdir}/k40d.service
%{_datadir}/applications/org.k40.K40Config.desktop
%{_datadir}/icons/hicolor/scalable/apps/org.k40.K40Config.svg
%{_metainfodir}/org.k40.K40Config.metainfo.xml

%changelog
* Sun Dec 27 2026 K40-Driver contributors - 0.1.1-1
- Ship the groups and dial functions of Huion's Windows driver as presets
- Scrolling with keys held

* Sun Dec 27 2026 K40-Driver contributors - 0.1.0-1
- Initial package
