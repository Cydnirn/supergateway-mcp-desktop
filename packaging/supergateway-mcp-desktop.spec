%{!?tagversion:%global tagversion 0.1.0}

Name:           supergateway-mcp-desktop
Version:        %{tagversion}
Release:        1%{?dist}
Summary:        Desktop control panel for the local MCP gateway

License:        MIT
URL:            https://github.com/Cydnirn/supergateway-mcp-desktop
ExclusiveArch:  x86_64

# Prebuilt binary, license, desktop entry, and icon are staged in SOURCES by the
# release workflow; nothing is compiled or post-processed here.
Source0:        supergateway-mcp-desktop
Source1:        LICENSE
Source2:        supergateway-mcp-desktop.desktop
Source3:        supergateway-mcp-desktop.png

%global debug_package %{nil}
%global __os_install_post %{nil}

%description
A Linux desktop control panel for managing this machine's local MCP gateway
(supergateway + oauth-front) through systemd user units. It reads unit state
over D-Bus, probes local health endpoints, streams journal logs, and shows the
gateway approval PIN on demand.

%prep
# Prebuilt binary: nothing to unpack.

%build
# Nothing to build.

%install
install -Dpm 0755 %{SOURCE0} %{buildroot}%{_bindir}/supergateway-mcp-desktop
install -Dpm 0644 %{SOURCE1} %{buildroot}%{_licensedir}/supergateway-mcp-desktop/LICENSE
install -Dpm 0644 %{SOURCE2} %{buildroot}%{_datadir}/applications/supergateway-mcp-desktop.desktop
install -Dpm 0644 %{SOURCE3} %{buildroot}%{_datadir}/icons/hicolor/512x512/apps/supergateway-mcp-desktop.png

%files
%{_bindir}/supergateway-mcp-desktop
%license %{_licensedir}/supergateway-mcp-desktop/LICENSE
%{_datadir}/applications/supergateway-mcp-desktop.desktop
%{_datadir}/icons/hicolor/512x512/apps/supergateway-mcp-desktop.png

%changelog
* Thu Dec 17 2026 Seno Aji <cydnirn.dev@gmail.com> - %{version}-1
- Initial package: prebuilt supergateway-mcp-desktop binary.
