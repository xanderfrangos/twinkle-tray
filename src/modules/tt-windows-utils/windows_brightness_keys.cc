#include <napi.h>
#include <windows.h>
#include <hidusage.h>
#include <hidpi.h>

#include <cstddef>
#include <cstdint>
#include <cwchar>
#include <string>
#include <vector>

namespace {

constexpr USAGE kConsumerUsagePage = 0x0C;
constexpr USAGE kConsumerControlUsage = 0x01;
constexpr USAGE kBrightnessIncrementUsage = 0x006F;
constexpr USAGE kBrightnessDecrementUsage = 0x0070;

// The device that sent the last brightness key. Only its reports can release
// that key; reports from other Consumer Control devices (media keys, a
// mouse's horizontal scrolling) say nothing about it.
HANDLE heldKeyDevice = NULL;

bool GetWindowHandle(const Napi::Value& value, HWND* handle)
{
    if (value.IsBigInt()) {
        bool lossless = false;
        uint64_t rawHandle = value.As<Napi::BigInt>().Uint64Value(&lossless);
        if (!lossless) return false;
        *handle = reinterpret_cast<HWND>(static_cast<uintptr_t>(rawHandle));
        return true;
    }

    if (value.IsNumber()) {
        *handle = reinterpret_cast<HWND>(
          static_cast<intptr_t>(value.As<Napi::Number>().Int64Value()));
        return true;
    }

    return false;
}

Napi::Boolean RegisterBrightnessKeys(const Napi::CallbackInfo& info)
{
    HWND hwnd = NULL;
    if (info.Length() < 1 || !GetWindowHandle(info[0], &hwnd) || hwnd == NULL) {
        return Napi::Boolean::New(info.Env(), false);
    }

    RAWINPUTDEVICE device = {};
    device.usUsagePage = kConsumerUsagePage;
    device.usUsage = kConsumerControlUsage;
    device.dwFlags = RIDEV_INPUTSINK;
    device.hwndTarget = hwnd;

    return Napi::Boolean::New(
      info.Env(), RegisterRawInputDevices(&device, 1, sizeof(device)) != FALSE);
}

Napi::Boolean UnregisterBrightnessKeys(const Napi::CallbackInfo& info)
{
    RAWINPUTDEVICE device = {};
    device.usUsagePage = kConsumerUsagePage;
    device.usUsage = kConsumerControlUsage;
    device.dwFlags = RIDEV_REMOVE;
    device.hwndTarget = NULL;

    return Napi::Boolean::New(
      info.Env(), RegisterRawInputDevices(&device, 1, sizeof(device)) != FALSE);
}

// Other Explorer surfaces (e.g. Snap Layouts) use the same XAML window
// class. Only the hardware indicator runs on this dedicated UI thread.
bool IsIndicatorThread(DWORD threadId)
{
    // Older Windows 10 builds don't export GetThreadDescription.
    using GetDescription = HRESULT(WINAPI*)(HANDLE, PWSTR*);
    static const auto getDescription = reinterpret_cast<GetDescription>(
      GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "GetThreadDescription"));
    if (!getDescription) return false;

    HANDLE thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, threadId);
    if (!thread) return false;
    PWSTR name = nullptr;
    const HRESULT result = getDescription(thread, &name);
    CloseHandle(thread);
    if (FAILED(result) || !name) return false;

    const bool matches = std::wcscmp(name, L"HardwareConfirmator UI Thread") == 0;
    LocalFree(name);
    return matches;
}

bool HideIndicator(DWORD shellPid, bool modern)
{
    const wchar_t* host = modern ? L"XamlExplorerHostIslandWindow" : L"NativeHWNDHost";
    HWND window = nullptr;
    while ((window = FindWindowExW(nullptr, window, host, nullptr)) != nullptr) {
        if (!IsWindowVisible(window)) continue;
        DWORD pid = 0;
        const DWORD threadId = GetWindowThreadProcessId(window, &pid);
        if (pid != shellPid) continue;

        if (modern) {
            if (!IsIndicatorThread(threadId)) continue;
        } else if (GetWindowTextLengthW(window) != 0 ||
                   !FindWindowExW(window, nullptr, L"DirectUIHWND", nullptr)) {
            continue;
        }

        // Dismiss this occurrence only. Explorer can reuse the window
        // for its next indicator without us restoring styles or focus.
        return ShowWindowAsync(window, SW_HIDE) != FALSE;
    }
    return false;
}

Napi::Boolean HideBrightnessPopup(const Napi::CallbackInfo& info)
{
    if (info.Length() < 1 || !info[0].IsBoolean()) {
        return Napi::Boolean::New(info.Env(), false);
    }

    DWORD shellPid = 0;
    GetWindowThreadProcessId(GetShellWindow(), &shellPid);
    // Only Windows 11 22H2 and later use the XAML host.
    const bool modern = info[0].As<Napi::Boolean>().Value();
    return Napi::Boolean::New(info.Env(), shellPid != 0 && HideIndicator(shellPid, modern));
}

std::string ReadBrightnessKey(HRAWINPUT inputHandle)
{
    UINT inputSize = 0;
    if (GetRawInputData(inputHandle,
                        RID_INPUT,
                        NULL,
                        &inputSize,
                        sizeof(RAWINPUTHEADER)) == static_cast<UINT>(-1) ||
        inputSize < sizeof(RAWINPUTHEADER)) {
        return "";
    }

    std::vector<BYTE> inputBuffer(inputSize);
    if (GetRawInputData(inputHandle,
                        RID_INPUT,
                        inputBuffer.data(),
                        &inputSize,
                        sizeof(RAWINPUTHEADER)) == static_cast<UINT>(-1)) {
        return "";
    }

    RAWINPUT* input = reinterpret_cast<RAWINPUT*>(inputBuffer.data());
    if (input->header.dwType != RIM_TYPEHID || input->header.hDevice == NULL) {
        return "";
    }

    UINT preparsedSize = 0;
    if (GetRawInputDeviceInfo(input->header.hDevice,
                              RIDI_PREPARSEDDATA,
                              NULL,
                              &preparsedSize) == static_cast<UINT>(-1) ||
        preparsedSize == 0) {
        return "";
    }

    std::vector<BYTE> preparsedBuffer(preparsedSize);
    if (GetRawInputDeviceInfo(input->header.hDevice,
                              RIDI_PREPARSEDDATA,
                              preparsedBuffer.data(),
                              &preparsedSize) == static_cast<UINT>(-1)) {
        return "";
    }

    PHIDP_PREPARSED_DATA preparsedData =
      reinterpret_cast<PHIDP_PREPARSED_DATA>(preparsedBuffer.data());
    HIDP_CAPS capabilities = {};
    if (HidP_GetCaps(preparsedData, &capabilities) != HIDP_STATUS_SUCCESS ||
        capabilities.UsagePage != kConsumerUsagePage ||
        capabilities.Usage != kConsumerControlUsage) {
        return "";
    }

    const RAWHID& hid = input->data.hid;
    const size_t dataOffset = input->data.hid.bRawData - inputBuffer.data();
    const size_t rawDataSize =
      static_cast<size_t>(hid.dwSizeHid) * static_cast<size_t>(hid.dwCount);
    if (hid.dwSizeHid == 0 || hid.dwCount == 0 ||
        dataOffset > inputBuffer.size() ||
        rawDataSize > inputBuffer.size() - dataOffset) {
        return "";
    }

    const ULONG maxUsageCount = HidP_MaxUsageListLength(
      HidP_Input, kConsumerUsagePage, preparsedData);
    if (maxUsageCount == 0) return "";

    std::vector<USAGE> usages(maxUsageCount);
    for (DWORD reportIndex = 0; reportIndex < hid.dwCount; reportIndex++) {
        PCHAR report = reinterpret_cast<PCHAR>(
          input->data.hid.bRawData + (reportIndex * hid.dwSizeHid));
        ULONG usageCount = maxUsageCount;
        NTSTATUS usageStatus = HidP_GetUsages(HidP_Input,
                                              kConsumerUsagePage,
                                              0,
                                              usages.data(),
                                              &usageCount,
                                              preparsedData,
                                              report,
                                              hid.dwSizeHid);
        if (usageStatus != HIDP_STATUS_SUCCESS) continue;
        for (ULONG usageIndex = 0; usageIndex < usageCount; usageIndex++) {
            if (usages[usageIndex] == kBrightnessIncrementUsage ||
                usages[usageIndex] == kBrightnessDecrementUsage) {
                heldKeyDevice = input->header.hDevice;
                return (usages[usageIndex] == kBrightnessIncrementUsage ? "up" : "down");
            }
        }
    }

    // A report from the same device without the key means it was let go:
    // either the zero-usage release report, or another key on that device
    // replacing it. Anything else is unrelated to the held key.
    if (heldKeyDevice != NULL && input->header.hDevice == heldKeyDevice) {
        heldKeyDevice = NULL;
        return "release";
    }
    return "other";
}

Napi::String GetBrightnessKey(const Napi::CallbackInfo& info)
{
    if (info.Length() < 1 || !info[0].IsBigInt()) {
        return Napi::String::New(info.Env(), "");
    }

    bool lossless = false;
    uint64_t rawHandle = info[0].As<Napi::BigInt>().Uint64Value(&lossless);
    if (!lossless || rawHandle == 0) {
        return Napi::String::New(info.Env(), "");
    }

    HRAWINPUT inputHandle = reinterpret_cast<HRAWINPUT>(
      static_cast<uintptr_t>(rawHandle));
    return Napi::String::New(info.Env(), ReadBrightnessKey(inputHandle));
}

} // namespace

Napi::Object Init(Napi::Env env, Napi::Object exports)
{
    exports.Set("register", Napi::Function::New(env, RegisterBrightnessKeys));
    exports.Set("unregister", Napi::Function::New(env, UnregisterBrightnessKeys));
    exports.Set("getKey", Napi::Function::New(env, GetBrightnessKey));
    exports.Set("hidePopup", Napi::Function::New(env, HideBrightnessPopup));
    return exports;
}

NODE_API_MODULE(NODE_GYP_MODULE_NAME, Init)
