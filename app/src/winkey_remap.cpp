// 2.1.0-test44: "Windows' Start off" (owner 2026-12-06: Windows' Start still came up at random moments on Win; he chose
// the full fix). Windows' own, documented key remapping (Scancode Map under HKLM\SYSTEM\CurrentControlSet\Control\
// Keyboard Layout, read at start-up) turns both Windows keys into F24, so Windows never receives a Windows key and can
// never open its Start from the keyboard. Domain Dock (and, when the dock is off or an elevated window is in front,
// Toolbox: winkey_relay.cpp) turns F24 back into the Windows key. Nothing else changes; a restart applies it.
// Undo: the switch, Undo Domain OS (Undo-DomainOS.ps1), or delete the value. A map the PC had before is kept: its
// other entries stay, and turning it off puts back exactly the value that was there.
#include <windows.h>

#include <string>
#include <vector>

namespace {
const wchar_t* kKbKey = L"SYSTEM\\CurrentControlSet\\Control\\Keyboard Layout";
const wchar_t* kBackupKey = L"SOFTWARE\\Domain OS\\Toolbox";
constexpr DWORD kLWin = 0xE05B, kRWin = 0xE05C, kF24 = 0x0076;

bool ReadMap(std::vector<BYTE>& v)
{
	HKEY k;
	if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, kKbKey, 0, KEY_READ | KEY_WOW64_64KEY, &k) != ERROR_SUCCESS) return false;
	DWORD type = 0, n = 0;
	bool ok = RegQueryValueExW(k, L"Scancode Map", nullptr, &type, nullptr, &n) == ERROR_SUCCESS && type == REG_BINARY;
	if (ok) { v.resize(n); ok = RegQueryValueExW(k, L"Scancode Map", nullptr, &type, v.data(), &n) == ERROR_SUCCESS; v.resize(n); }
	RegCloseKey(k);
	return ok;
}

// The entries (new << 0 | old << 16) of a map, without the terminator; empty when there is no valid map.
std::vector<DWORD> Entries(const std::vector<BYTE>& v)
{
	std::vector<DWORD> e;
	if (v.size() < 16) return e;
	DWORD count = *(const DWORD*)(v.data() + 8);
	if (count < 1 || v.size() < 12 + (size_t)count * 4) return e;
	for (DWORD i = 0; i + 1 < count; ++i) e.push_back(*(const DWORD*)(v.data() + 12 + i * 4));
	return e;
}

std::vector<BYTE> Build(const std::vector<DWORD>& e)
{
	std::vector<BYTE> v(12 + (e.size() + 1) * 4, 0);
	*(DWORD*)(v.data() + 8) = (DWORD)e.size() + 1;
	for (size_t i = 0; i < e.size(); ++i) *(DWORD*)(v.data() + 12 + i * 4) = e[i];
	return v;
}

bool Ours(DWORD x) { return x == (kF24 | (kLWin << 16)) || x == (kF24 | (kRWin << 16)); }
} // namespace

bool WinRemapOn()
{
	std::vector<BYTE> v;
	if (!ReadMap(v)) return false;
	int n = 0;
	for (DWORD x : Entries(v)) if (Ours(x)) ++n;
	return n == 2;
}

// On: keep the old value (once), drop entries for the Windows keys, add ours. Off: the old value back exactly (or no
// value), else just our entries out. Returns an empty string or the error.
std::wstring WinRemapSet(bool on)
{
	HKEY kb, bk;
	if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, kKbKey, 0, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY, &kb) != ERROR_SUCCESS) return L"cannot open the Keyboard Layout key";
	if (RegCreateKeyExW(HKEY_LOCAL_MACHINE, kBackupKey, 0, nullptr, 0, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY, nullptr, &bk, nullptr) != ERROR_SUCCESS) { RegCloseKey(kb); return L"cannot open the Toolbox key"; }
	std::vector<BYTE> cur;
	bool had = ReadMap(cur);
	std::wstring err;
	if (on)
	{
		DWORD t = 0, n = 0;
		if (RegQueryValueExW(bk, L"ScancodeMapBefore", nullptr, &t, nullptr, &n) != ERROR_SUCCESS)   // the original, once
		{
			if (had) RegSetValueExW(bk, L"ScancodeMapBefore", 0, REG_BINARY, cur.data(), (DWORD)cur.size());
			else { DWORD none = 1; RegSetValueExW(bk, L"ScancodeMapBefore", 0, REG_DWORD, (const BYTE*)&none, 4); }   // "there was none"
		}
		std::vector<DWORD> e;
		for (DWORD x : Entries(cur)) if ((x >> 16) != kLWin && (x >> 16) != kRWin) e.push_back(x);
		e.push_back(kF24 | (kLWin << 16));
		e.push_back(kF24 | (kRWin << 16));
		std::vector<BYTE> v = Build(e);
		if (RegSetValueExW(kb, L"Scancode Map", 0, REG_BINARY, v.data(), (DWORD)v.size()) != ERROR_SUCCESS) err = L"cannot write Scancode Map";
	}
	else
	{
		DWORD t = 0, n = 0;
		if (RegQueryValueExW(bk, L"ScancodeMapBefore", nullptr, &t, nullptr, &n) == ERROR_SUCCESS)
		{
			std::vector<BYTE> old(n);
			RegQueryValueExW(bk, L"ScancodeMapBefore", nullptr, &t, old.data(), &n);
			if (t == REG_BINARY) { if (RegSetValueExW(kb, L"Scancode Map", 0, REG_BINARY, old.data(), n) != ERROR_SUCCESS) err = L"cannot write Scancode Map"; }
			else RegDeleteValueW(kb, L"Scancode Map");
			if (err.empty()) RegDeleteValueW(bk, L"ScancodeMapBefore");
		}
		else if (had)
		{
			std::vector<DWORD> e;
			for (DWORD x : Entries(cur)) if (!Ours(x)) e.push_back(x);
			if (e.empty()) RegDeleteValueW(kb, L"Scancode Map");
			else { std::vector<BYTE> v = Build(e); RegSetValueExW(kb, L"Scancode Map", 0, REG_BINARY, v.data(), (DWORD)v.size()); }
		}
	}
	RegCloseKey(bk);
	RegCloseKey(kb);
	return err;
}

// 2.1.0-test70: the minute Windows started (a stable id of this boot) and a marker of "the remapping was taken off
// during this boot": Windows still applies the boot-time map until the next restart, so the relay must run until then.
static unsigned long long BootMinute()
{
	FILETIME ft; GetSystemTimeAsFileTime(&ft);
	unsigned long long now = ((unsigned long long)ft.dwHighDateTime << 32) | ft.dwLowDateTime;
	return (now - GetTickCount64() * 10000ULL) / 600000000ULL;
}
void WinRemapMarkRemovedThisBoot()
{
	HKEY k;
	if (RegCreateKeyExW(HKEY_LOCAL_MACHINE, kBackupKey, 0, nullptr, 0, KEY_WRITE | KEY_WOW64_64KEY, nullptr, &k, nullptr) != ERROR_SUCCESS) return;
	unsigned long long b = BootMinute();
	RegSetValueExW(k, L"WinRemapRemovedBoot", 0, REG_QWORD, (const BYTE*)&b, sizeof b);
	RegCloseKey(k);
}
bool WinRemapStillInEffect()
{
	if (WinRemapOn()) return true;
	HKEY k;
	if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, kBackupKey, 0, KEY_READ | KEY_WOW64_64KEY, &k) != ERROR_SUCCESS) return false;
	unsigned long long b = 0; DWORD n = sizeof b, t = 0;
	bool got = RegQueryValueExW(k, L"WinRemapRemovedBoot", nullptr, &t, (BYTE*)&b, &n) == ERROR_SUCCESS && t == REG_QWORD;
	RegCloseKey(k);
	unsigned long long now = BootMinute();
	return got && (b + 2 >= now && now + 2 >= b);
}
