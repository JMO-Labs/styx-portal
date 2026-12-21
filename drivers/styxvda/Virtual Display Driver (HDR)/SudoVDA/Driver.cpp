/*++

Copyright (c) Microsoft Corporation

Abstract:

	This module contains a sample implementation of an indirect display driver. See the included README.md file and the
	various TODO blocks throughout this file and all accompanying files for information on building a production driver.

	MSDN documentation on indirect displays can be found at https://msdn.microsoft.com/en-us/library/windows/hardware/mt761968(v=vs.85).aspx.

Environment:

	User Mode, UMDF

--*/

#include "Driver.h"
#include "edid.h"

#include <algorithm>
#include <tuple>
#include <list>
#include <iostream>
#include <thread>
#include <mutex>

#include <AdapterOption.h>
#include <sudovda-ioctl.h>

using namespace std;
using namespace Microsoft::IndirectDisp;
using namespace Microsoft::WRL;
using namespace SUDOVDA;

LUID preferredAdapterLuid{};
bool preferredAdapterChanged = false;

std::mutex monitorListOp;
// Lowest free slot first: a display reuses the connector (and monitor id) of the last one
// closed, so Windows finds the layout the agent saved for that set of displays instead of
// extending the desktop onto the physical screens for a set it has never seen.
std::priority_queue<size_t, std::vector<size_t>, std::greater<size_t>> freeConnectorSlots;
std::list<IndirectMonitorContext*> monitorCtxList;

bool isHDRSupported = false;
bool testMode = false;
DWORD watchdogTimeout = 3; // seconds
DWORD watchdogCountdown = 0;
std::thread watchdogThread;

DWORD MaxVirtualMonitorCount = 10;
IDDCX_BITS_PER_COMPONENT SDRBITS = IDDCX_BITS_PER_COMPONENT_8;
IDDCX_BITS_PER_COMPONENT HDRBITS = IDDCX_BITS_PER_COMPONENT_10;

#pragma region SampleMonitors

static const UINT mode_scale_factors[] = {
	// Put 100 at the first for convenience and fool proof
	100,
	50,
	75,
	125,
	150,
};

// Default modes reported for edid-less monitors. The second mode is set as preferred
static const struct VirtualMonitorMode s_DefaultModes[] = {
	{800, 600, 30000},
	{800, 600, 59940},
	{800, 600, 60000},
	{800, 600, 72000},
	{800, 600, 90000},
	{800, 600, 120000},
	{800, 600, 144000},
	{800, 600, 240000},
	{1280, 720, 30000},
	{1280, 720, 59940},
	{1280, 720, 60000},
	{1280, 720, 72000},
	{1280, 720, 90000},
	{1280, 720, 120000},
	{1280, 720, 144000},
	{1366, 768, 30000},
	{1366, 768, 59940},
	{1366, 768, 60000},
	{1366, 768, 72000},
	{1366, 768, 90000},
	{1366, 768, 120000},
	{1366, 768, 144000},
	{1366, 768, 240000},
	{1920, 1080, 30000},
	{1920, 1080, 59940},
	{1920, 1080, 60000},
	{1920, 1080, 72000},
	{1920, 1080, 90000},
	{1920, 1080, 120000},
	{1920, 1080, 144000},
	{1920, 1080, 240000},
	{2560, 1440, 30000},
	{2560, 1440, 59940},
	{2560, 1440, 60000},
	{2560, 1440, 72000},
	{2560, 1440, 90000},
	{2560, 1440, 120000},
	{2560, 1440, 144000},
	{2560, 1440, 240000},
	{3840, 2160, 30000},
	{3840, 2160, 59940},
	{3840, 2160, 60000},
	{3840, 2160, 72000},
	{3840, 2160, 90000},
	{3840, 2160, 120000},
	{3840, 2160, 144000},
	{3840, 2160, 240000},

	// // Valve Index (1440x1600 per eye -> 2880x1600 combined)
	// {2880, 1600, 60000},
	// {2880, 1600, 72000},
	// {2880, 1600, 90000},
	// {2880, 1600, 120000},
	// {2880, 1600, 144000},
	// {2880, 1600, 240000},

	// // Meta Quest 2 (1832x1920 per eye -> 3664x1920 combined)
	// {3664, 1920, 60000},
	// {3664, 1920, 72000},
	// {3664, 1920, 90000},
	// {3664, 1920, 120000},
	// {3664, 1920, 144000},
	// {3664, 1920, 240000},

	// // Meta Quest 3 (2064x2208 per eye -> 4128x2208 combined)
	// {4128, 2208, 60000},
	// {4128, 2208, 72000},
	// {4128, 2208, 90000},
	// {4128, 2208, 120000},
	// {4128, 2208, 144000},
	// {4128, 2208, 240000},

	// // Apple Vision Pro (3660x3142 per eye -> 7320x3142 combined)
	// {7320, 3142, 60000},
	// {7320, 3142, 72000},
	// {7320, 3142, 90000},
	// {7320, 3142, 120000},
	// {7320, 3142, 144000},
	// {7320, 3142, 240000},
};

#pragma endregion

#pragma region helpers

static inline void FillSignalInfo(DISPLAYCONFIG_VIDEO_SIGNAL_INFO& Mode, DWORD Width, DWORD Height, DWORD VSync, bool bMonitorMode)
{
	Mode.totalSize.cx = Mode.activeSize.cx = Width;
	Mode.totalSize.cy = Mode.activeSize.cy = Height;

	// See https://docs.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-displayconfig_video_signal_info
	Mode.AdditionalSignalInfo.vSyncFreqDivider = bMonitorMode ? 0 : 1;
	Mode.AdditionalSignalInfo.videoStandard = 255;

	DWORD Denominator = 1000;

	if (isHDRSupported) {
		if (VSync < 1000) {
			VSync *= 1000;
		}
	} else {
		if (VSync % 1000 > 500) {
			VSync = (VSync / 1000) + 1;
		} else {
			VSync /= 1000;
		}
		Denominator = 1;
	}

	Mode.vSyncFreq.Numerator = VSync;
	Mode.vSyncFreq.Denominator = Denominator;
	Mode.hSyncFreq.Numerator = VSync * Height;
	Mode.hSyncFreq.Denominator = Denominator;

	Mode.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_PROGRESSIVE;

	Mode.pixelRate = ((UINT64) VSync) * ((UINT64) Width) * ((UINT64) Height) / Denominator;
}

static IDDCX_MONITOR_MODE CreateIddCxMonitorMode(DWORD Width, DWORD Height, DWORD VSync, IDDCX_MONITOR_MODE_ORIGIN Origin = IDDCX_MONITOR_MODE_ORIGIN_DRIVER)
{
	IDDCX_MONITOR_MODE Mode = {};

	Mode.Size = sizeof(Mode);
	Mode.Origin = Origin;
	FillSignalInfo(Mode.MonitorVideoSignalInfo, Width, Height, VSync, true);

	return Mode;
}

static IDDCX_MONITOR_MODE2 CreateIddCxMonitorMode2(DWORD Width, DWORD Height, DWORD VSync, IDDCX_MONITOR_MODE_ORIGIN Origin = IDDCX_MONITOR_MODE_ORIGIN_DRIVER)
{
	IDDCX_MONITOR_MODE2 Mode = {};

	Mode.Size = sizeof(Mode);
	Mode.Origin = Origin;
	Mode.BitsPerComponent.Rgb = SDRBITS | HDRBITS;
	FillSignalInfo(Mode.MonitorVideoSignalInfo, Width, Height, VSync, true);

	return Mode;
}

static IDDCX_TARGET_MODE CreateIddCxTargetMode(DWORD Width, DWORD Height, DWORD VSync)
{
	IDDCX_TARGET_MODE Mode = {};

	Mode.Size = sizeof(Mode);
	FillSignalInfo(Mode.TargetVideoSignalInfo.targetVideoSignalInfo, Width, Height, VSync, false);

	return Mode;
}

static IDDCX_TARGET_MODE2 CreateIddCxTargetMode2(DWORD Width, DWORD Height, DWORD VSync)
{
	IDDCX_TARGET_MODE2 Mode = {};

	Mode.Size = sizeof(Mode);
	Mode.BitsPerComponent.Rgb = SDRBITS | HDRBITS;
	FillSignalInfo(Mode.TargetVideoSignalInfo.targetVideoSignalInfo, Width, Height, VSync, false);

	return Mode;
}

#pragma endregion

extern "C" DRIVER_INITIALIZE DriverEntry;

EVT_WDF_DRIVER_UNLOAD SudoVDADriverUnload;
EVT_WDF_FILE_CLEANUP SudoVDAFileCleanup;
EVT_WDF_DRIVER_DEVICE_ADD SudoVDADeviceAdd;
EVT_WDF_DEVICE_D0_ENTRY SudoVDADeviceD0Entry;

EVT_IDD_CX_ADAPTER_INIT_FINISHED SudoVDAAdapterInitFinished;
EVT_IDD_CX_ADAPTER_COMMIT_MODES SudoVDAAdapterCommitModes;

EVT_IDD_CX_PARSE_MONITOR_DESCRIPTION SudoVDAParseMonitorDescription;
EVT_IDD_CX_MONITOR_GET_DEFAULT_DESCRIPTION_MODES SudoVDAMonitorGetDefaultModes;
EVT_IDD_CX_MONITOR_QUERY_TARGET_MODES SudoVDAMonitorQueryModes;

EVT_IDD_CX_MONITOR_ASSIGN_SWAPCHAIN SudoVDAMonitorAssignSwapChain;
EVT_IDD_CX_MONITOR_UNASSIGN_SWAPCHAIN SudoVDAMonitorUnassignSwapChain;

EVT_IDD_CX_ADAPTER_QUERY_TARGET_INFO SudoVDAAdapterQueryTargetInfo;
EVT_IDD_CX_MONITOR_SET_DEFAULT_HDR_METADATA SudoVDAMonitorSetDefaultHdrMetadata;
EVT_IDD_CX_PARSE_MONITOR_DESCRIPTION2 SudoVDAParseMonitorDescription2;
EVT_IDD_CX_MONITOR_QUERY_TARGET_MODES2 SudoVDAMonitorQueryModes2;
EVT_IDD_CX_ADAPTER_COMMIT_MODES2 SudoVDAAdapterCommitModes2;

EVT_IDD_CX_MONITOR_SET_GAMMA_RAMP SudoVDAMonitorSetGammaRamp;

struct IndirectDeviceContextWrapper
{
	IndirectDeviceContext* pContext;

	void Cleanup()
	{
		delete pContext;
		pContext = nullptr;
	}
};

struct IndirectMonitorContextWrapper
{
	IndirectMonitorContext* pContext;

	void Cleanup()
	{
		delete pContext;
		pContext = nullptr;
	}
};

// This macro creates the methods for accessing an IndirectDeviceContextWrapper as a context for a WDF object
WDF_DECLARE_CONTEXT_TYPE(IndirectDeviceContextWrapper);
WDF_DECLARE_CONTEXT_TYPE(IndirectMonitorContextWrapper);

extern "C" BOOL WINAPI DllMain(
	_In_ HINSTANCE hInstance,
	_In_ UINT dwReason,
	_In_opt_ LPVOID lpReserved)
{
	UNREFERENCED_PARAMETER(hInstance);
	UNREFERENCED_PARAMETER(lpReserved);
	UNREFERENCED_PARAMETER(dwReason);

	return TRUE;
}

void LoadSettings() {
	HKEY hKey;
	DWORD bufferSize;
	LONG lResult;

	// Open the registry key
	lResult = RegOpenKeyExW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Styx\\StyxVDA", 0, KEY_READ, &hKey);
	if (lResult != ERROR_SUCCESS) {
		return;
	}

	// Query gpuName
	wchar_t gpuName[128];
	bufferSize = sizeof(gpuName);
	lResult = RegQueryValueExW(hKey, L"gpuName", NULL, NULL, (LPBYTE)gpuName, &bufferSize);
	if (lResult == ERROR_SUCCESS) {
		AdapterOption adapterOpt = AdapterOption();
		adapterOpt.selectGPU(gpuName);

		preferredAdapterLuid = adapterOpt.adapterLuid;
		preferredAdapterChanged = adapterOpt.hasTargetAdapter;
	}

	// Query Test mode
	DWORD _testMode;
	bufferSize = sizeof(DWORD);
	lResult = RegQueryValueExW(hKey, L"testMode", NULL, NULL, (LPBYTE)&_testMode, &bufferSize);
	if (lResult == ERROR_SUCCESS) {
		testMode = !!_testMode;
	}

	// Query watchdog
	DWORD _watchdogTimeout;
	bufferSize = sizeof(DWORD);
	lResult = RegQueryValueExW(hKey, L"watchdog", NULL, NULL, (LPBYTE)&_watchdogTimeout, &bufferSize);
	if (lResult == ERROR_SUCCESS) {
		watchdogTimeout = _watchdogTimeout;
	}

	// Query Max monitor count
	DWORD _maxMonitorCount;
	bufferSize = sizeof(DWORD);
	lResult = RegQueryValueExW(hKey, L"maxMonitors", NULL, NULL, (LPBYTE)&_maxMonitorCount, &bufferSize);
	if (lResult == ERROR_SUCCESS) {
		MaxVirtualMonitorCount = _maxMonitorCount;
	}

	// Query SDRBits
	DWORD _sdrBits;
	bufferSize = sizeof(DWORD);
	lResult = RegQueryValueExW(hKey, L"sdrBits", NULL, NULL, (LPBYTE)&_sdrBits, &bufferSize);
	if (lResult == ERROR_SUCCESS) {
		if (_sdrBits == 10) {
			SDRBITS = IDDCX_BITS_PER_COMPONENT_10;
		}
	}

	// Query HDRBits
	DWORD _hdrBits;
	bufferSize = sizeof(DWORD);
	lResult = RegQueryValueExW(hKey, L"hdrBits", NULL, NULL, (LPBYTE)&_hdrBits, &bufferSize);
	if (lResult == ERROR_SUCCESS) {
		if (_hdrBits == 12) {
			HDRBITS = IDDCX_BITS_PER_COMPONENT_12;
		}
	}

	// Close the registry key
	RegCloseKey(hKey);
}

void DisconnectAllMonitors() {
	std::lock_guard<std::mutex> lg(monitorListOp);

	if (monitorCtxList.empty()) {
		return;
	}

	for (auto it = monitorCtxList.begin(); it != monitorCtxList.end(); ++it) {
		auto* ctx = *it;
		// Remove the monitor
		freeConnectorSlots.push(ctx->connectorId);
		IddCxMonitorDeparture(ctx->GetMonitor());
	}

	monitorCtxList.clear();
}

void RunWatchdog() {
	if (watchdogTimeout) {
		watchdogCountdown = watchdogTimeout;
		watchdogThread = std::thread([]{
			for (;;) {
				if (watchdogTimeout) {
					Sleep(1000);

					if (!watchdogCountdown || monitorCtxList.empty()) {
						continue;
					}

					watchdogCountdown -= 1;

					if (!watchdogCountdown) {
						DisconnectAllMonitors();
					}
				} else {
					DisconnectAllMonitors();
					return;
				}
			}
		});
	}
}

void SetHighPriority() {
	SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
}

_Use_decl_annotations_
extern "C" NTSTATUS DriverEntry(
	PDRIVER_OBJECT  pDriverObject,
	PUNICODE_STRING pRegistryPath
)
{
	LoadSettings();

	WDF_DRIVER_CONFIG Config;
	NTSTATUS Status;

	WDF_OBJECT_ATTRIBUTES Attributes;
	WDF_OBJECT_ATTRIBUTES_INIT(&Attributes);

	WDF_DRIVER_CONFIG_INIT(&Config,
		SudoVDADeviceAdd
	);

	Config.EvtDriverUnload = SudoVDADriverUnload;

	Status = WdfDriverCreate(pDriverObject, pRegistryPath, &Attributes, &Config, WDF_NO_HANDLE);
	if (!NT_SUCCESS(Status))
	{
		return Status;
	}

	RunWatchdog();

	SetHighPriority();

	return Status;
}

// The closing handle's displays depart, as IOCTL_REMOVE_VIRTUAL_DISPLAY would remove them.
void SudoVDAFileCleanup(_In_ WDFFILEOBJECT FileObject) {
	std::lock_guard<std::mutex> lg(monitorListOp);
	for (auto it = monitorCtxList.begin(); it != monitorCtxList.end();) {
		auto* ctx = *it;
		if (ctx->owner == FileObject) {
			freeConnectorSlots.push(ctx->connectorId);
			IddCxMonitorDeparture(ctx->GetMonitor());
			it = monitorCtxList.erase(it);
		} else {
			++it;
		}
	}
}

_Use_decl_annotations_
void SudoVDADriverUnload(_In_ WDFDRIVER) {
	if (watchdogTimeout > 0) {
		watchdogTimeout = 0;
		watchdogThread.join();
	} else {
		DisconnectAllMonitors();
	}
}

VOID SudoVDAIoDeviceControl(
	_In_ WDFDEVICE Device,
	_In_ WDFREQUEST Request,
	_In_ size_t OutputBufferLength,
	_In_ size_t InputBufferLength,
	_In_ ULONG IoControlCode
);

_Use_decl_annotations_
NTSTATUS SudoVDADeviceAdd(WDFDRIVER Driver, PWDFDEVICE_INIT pDeviceInit)
{
	NTSTATUS Status = STATUS_SUCCESS;
	WDF_PNPPOWER_EVENT_CALLBACKS PnpPowerCallbacks;

	UNREFERENCED_PARAMETER(Driver);

	// Register for power callbacks - in this sample only power-on is needed
	WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&PnpPowerCallbacks);
	PnpPowerCallbacks.EvtDeviceD0Entry = SudoVDADeviceD0Entry;
	WdfDeviceInitSetPnpPowerEventCallbacks(pDeviceInit, &PnpPowerCallbacks);

	// Displays belong to the handle that added them: its cleanup, which also runs when the
	// client process dies, removes them.
	WDF_FILEOBJECT_CONFIG FileConfig;
	WDF_FILEOBJECT_CONFIG_INIT(&FileConfig, WDF_NO_EVENT_CALLBACK, WDF_NO_EVENT_CALLBACK, SudoVDAFileCleanup);
	WdfDeviceInitSetFileObjectConfig(pDeviceInit, &FileConfig, WDF_NO_OBJECT_ATTRIBUTES);

	IDD_CX_CLIENT_CONFIG IddConfig;
	IDD_CX_CLIENT_CONFIG_INIT(&IddConfig);

	// If the driver wishes to handle custom IoDeviceControl requests, it's necessary to use this callback since IddCx
	// redirects IoDeviceControl requests to an internal queue.
	IddConfig.EvtIddCxDeviceIoControl = SudoVDAIoDeviceControl;

	IddConfig.EvtIddCxAdapterInitFinished = SudoVDAAdapterInitFinished;

	IddConfig.EvtIddCxMonitorGetDefaultDescriptionModes = SudoVDAMonitorGetDefaultModes;
	IddConfig.EvtIddCxMonitorAssignSwapChain = SudoVDAMonitorAssignSwapChain;
	IddConfig.EvtIddCxMonitorUnassignSwapChain = SudoVDAMonitorUnassignSwapChain;

	if (IDD_IS_FIELD_AVAILABLE(IDD_CX_CLIENT_CONFIG, EvtIddCxAdapterQueryTargetInfo))
	{
		isHDRSupported = true;
		IddConfig.EvtIddCxAdapterQueryTargetInfo = SudoVDAAdapterQueryTargetInfo;
		IddConfig.EvtIddCxMonitorSetDefaultHdrMetaData = SudoVDAMonitorSetDefaultHdrMetadata;
		IddConfig.EvtIddCxParseMonitorDescription2 = SudoVDAParseMonitorDescription2;
		IddConfig.EvtIddCxMonitorQueryTargetModes2 = SudoVDAMonitorQueryModes2;
		IddConfig.EvtIddCxAdapterCommitModes2 = SudoVDAAdapterCommitModes2;
		IddConfig.EvtIddCxMonitorSetGammaRamp = SudoVDAMonitorSetGammaRamp;
	} else {
		IddConfig.EvtIddCxParseMonitorDescription = SudoVDAParseMonitorDescription;
		IddConfig.EvtIddCxMonitorQueryTargetModes = SudoVDAMonitorQueryModes;
		IddConfig.EvtIddCxAdapterCommitModes = SudoVDAAdapterCommitModes;
	}

	Status = IddCxDeviceInitConfig(pDeviceInit, &IddConfig);
	if (!NT_SUCCESS(Status))
	{
		return Status;
	}

	WDF_OBJECT_ATTRIBUTES Attr;
	WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&Attr, IndirectDeviceContextWrapper);
	Attr.EvtCleanupCallback = [](WDFOBJECT Object)
	{
		// Automatically cleanup the context when the WDF object is about to be deleted
		auto* pContext = WdfObjectGet_IndirectDeviceContextWrapper(Object);
		if (pContext)
		{
			pContext->Cleanup();
		}
	};

	WDFDEVICE Device = nullptr;
	Status = WdfDeviceCreate(&pDeviceInit, &Attr, &Device);
	if (!NT_SUCCESS(Status))
	{
		return Status;
	}

	Status = WdfDeviceCreateDeviceInterface(
		Device,
		&SUVDA_INTERFACE_GUID,
		NULL
	);

	if (!NT_SUCCESS(Status)) {
		return Status;
	}

	Status = IddCxDeviceInitialize(Device);

	// Create a new device context object and attach it to the WDF device object
	auto* pContext = WdfObjectGet_IndirectDeviceContextWrapper(Device);
	pContext->pContext = new IndirectDeviceContext(Device);

	return Status;
}

_Use_decl_annotations_
NTSTATUS SudoVDADeviceD0Entry(WDFDEVICE Device, WDF_POWER_DEVICE_STATE PreviousState)
{
	UNREFERENCED_PARAMETER(PreviousState);

	// This function is called by WDF to start the device in the fully-on power state.

	auto* pContext = WdfObjectGet_IndirectDeviceContextWrapper(Device);
	pContext->pContext->InitAdapter();

	return STATUS_SUCCESS;
}

#pragma region Direct3DDevice

Direct3DDevice::Direct3DDevice(LUID AdapterLuid) : AdapterLuid(AdapterLuid)
{
}

Direct3DDevice::Direct3DDevice()
{
	AdapterLuid = {};
}

HRESULT Direct3DDevice::Init()
{
	// The DXGI factory could be cached, but if a new render adapter appears on the system, a new factory needs to be
	// created. If caching is desired, check DxgiFactory->IsCurrent() each time and recreate the factory if !IsCurrent.
	HRESULT hr = CreateDXGIFactory2(0, IID_PPV_ARGS(&DxgiFactory));
	if (FAILED(hr))
	{
		return hr;
	}

	// Find the specified render adapter
	hr = DxgiFactory->EnumAdapterByLuid(AdapterLuid, IID_PPV_ARGS(&Adapter));
	if (FAILED(hr))
	{
		return hr;
	}

	// Create a D3D device using the render adapter. BGRA support is required by the WHQL test suite.
	hr = D3D11CreateDevice(Adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, &Device, nullptr, &DeviceContext);
	if (FAILED(hr))
	{
		// If creating the D3D device failed, it's possible the render GPU was lost (e.g. detachable GPU) or else the
		// system is in a transient state.
		return hr;
	}

	return S_OK;
}

#pragma endregion

#pragma region SwapChainProcessor

SwapChainProcessor::SwapChainProcessor(IDDCX_SWAPCHAIN hSwapChain, shared_ptr<Direct3DDevice> Device, HANDLE NewFrameEvent)
	: m_hSwapChain(hSwapChain), m_Device(Device), m_hAvailableBufferEvent(NewFrameEvent)
{
	m_hTerminateEvent.Attach(CreateEvent(nullptr, FALSE, FALSE, nullptr));

	// Held until the thread ends: the OS can destroy the swap-chain while the thread still uses it (a
	// failed acquire during teardown), and a reference keeps its memory valid until then.
	WdfObjectReference((WDFOBJECT)m_hSwapChain);

	// Immediately create and run the swap-chain processing thread, passing 'this' as the thread parameter
	m_hThread.Attach(CreateThread(nullptr, 0, RunThread, this, 0, nullptr));
	if (!m_hThread.Get()) {
		WdfObjectDereference((WDFOBJECT)m_hSwapChain);
	}
}

SwapChainProcessor::~SwapChainProcessor()
{
	// Alert the swap-chain processing thread to terminate
	m_Stopping = true;
	SetEvent(m_hTerminateEvent.Get());

	if (m_hThread.Get())
	{
		// Wait for the thread to terminate
		WaitForSingleObject(m_hThread.Get(), INFINITE);
	}
}

DWORD CALLBACK SwapChainProcessor::RunThread(LPVOID Argument)
{
	reinterpret_cast<SwapChainProcessor*>(Argument)->Run();
	return 0;
}

void SwapChainProcessor::Run()
{
	// For improved performance, make use of the Multimedia Class Scheduler Service, which will intelligently
	// prioritize this thread for improved throughput in high CPU-load scenarios.
	DWORD AvTask = 0;
	HANDLE AvTaskHandle = AvSetMmThreadCharacteristicsW(L"DisplayPostProcessing", &AvTask);

	RunCore();

	// A loop that failed deletes its swap-chain so the system provides a new one. A loop told to stop
	// leaves it: the stop comes from an unassign, a new assign or a departure, and the OS destroys that
	// swap-chain itself, so deleting it here would free it twice (a host crash under display churn).
	if (!m_Stopping) {
		WdfObjectDelete((WDFOBJECT)m_hSwapChain);
	}
	WdfObjectDereference((WDFOBJECT)m_hSwapChain);
	m_hSwapChain = nullptr;

	AvRevertMmThreadCharacteristics(AvTaskHandle);
}

void SwapChainProcessor::RunCore()
{
	// Get the DXGI device interface
	ComPtr<IDXGIDevice> DxgiDevice;
	HRESULT hr = m_Device->Device.As(&DxgiDevice);
	if (FAILED(hr))
	{
		return;
	}

	IDARG_IN_SWAPCHAINSETDEVICE SetDevice = {};
	SetDevice.pDevice = DxgiDevice.Get();

	hr = IddCxSwapChainSetDevice(m_hSwapChain, &SetDevice);
	if (FAILED(hr))
	{
		return;
	}

	// Acquire and release buffers in a loop
	for (;;)
	{
		ComPtr<IDXGIResource> AcquiredBuffer;

		IDXGIResource* pSurface;

		if (IDD_IS_FUNCTION_AVAILABLE(IddCxSwapChainReleaseAndAcquireBuffer2)) {
			IDARG_IN_RELEASEANDACQUIREBUFFER2 BufferInArgs = {};
			BufferInArgs.Size = sizeof(BufferInArgs);
			IDARG_OUT_RELEASEANDACQUIREBUFFER2 Buffer = {};
			hr = IddCxSwapChainReleaseAndAcquireBuffer2(m_hSwapChain, &BufferInArgs, &Buffer);
			pSurface = Buffer.MetaData.pSurface;
		}
		else
		{
			IDARG_OUT_RELEASEANDACQUIREBUFFER Buffer = {};
			hr = IddCxSwapChainReleaseAndAcquireBuffer(m_hSwapChain, &Buffer);
			pSurface = Buffer.MetaData.pSurface;
		}

		// Ask for the next buffer from the producer
		// IDARG_OUT_RELEASEANDACQUIREBUFFER Buffer = {};
		// hr = IddCxSwapChainReleaseAndAcquireBuffer(m_hSwapChain, &Buffer);

		// AcquireBuffer immediately returns STATUS_PENDING if no buffer is yet available
		if (hr == E_PENDING)
		{
			// We must wait for a new buffer
			HANDLE WaitHandles [] =
			{
				m_hAvailableBufferEvent,
				m_hTerminateEvent.Get()
			};
			DWORD WaitResult = WaitForMultipleObjects(ARRAYSIZE(WaitHandles), WaitHandles, FALSE, 16);
			if (WaitResult == WAIT_OBJECT_0 || WaitResult == WAIT_TIMEOUT)
			{
				// We have a new buffer, so try the AcquireBuffer again
				continue;
			}
			else if (WaitResult == WAIT_OBJECT_0 + 1)
			{
				// We need to terminate
				break;
			}
			else
			{
				// The wait was cancelled or something unexpected happened
				hr = HRESULT_FROM_WIN32(WaitResult);
				break;
			}
		}
		else if (SUCCEEDED(hr))
		{
			// We have new frame to process, the surface has a reference on it that the driver has to release
			AcquiredBuffer.Attach(pSurface);

			// ==============================
			// TODO: Process the frame here
			//
			// This is the most performance-critical section of code in an IddCx driver. It's important that whatever
			// is done with the acquired surface be finished as quickly as possible. This operation could be:
			//  * a GPU copy to another buffer surface for later processing (such as a staging surface for mapping to CPU memory)
			//  * a GPU encode operation
			//  * a GPU VPBlt to another surface
			//  * a GPU custom compute shader encode operation
			// ==============================

			// We have finished processing this frame hence we release the reference on it.
			// If the driver forgets to release the reference to the surface, it will be leaked which results in the
			// surfaces being left around after swapchain is destroyed.
			// NOTE: Although in this sample we release reference to the surface here; the driver still
			// owns the Buffer.MetaData.pSurface surface until IddCxSwapChainReleaseAndAcquireBuffer returns
			// S_OK and gives us a new frame, a driver may want to use the surface in future to re-encode the desktop
			// for better quality if there is no new frame for a while
			AcquiredBuffer.Reset();

			// Indicate to OS that we have finished inital processing of the frame, it is a hint that
			// OS could start preparing another frame
			hr = IddCxSwapChainFinishedProcessingFrame(m_hSwapChain);
			if (FAILED(hr))
			{
				break;
			}

			// ==============================
			// TODO: Report frame statistics once the asynchronous encode/send work is completed
			//
			// Drivers should report information about sub-frame timings, like encode time, send time, etc.
			// ==============================
			// IddCxSwapChainReportFrameStatistics(m_hSwapChain, ...);
		}
		else
		{
			// The swap-chain was likely abandoned (e.g. DXGI_ERROR_ACCESS_LOST), so exit the processing loop
			break;
		}
	}
}

#pragma endregion

#pragma region IndirectDeviceContext

IndirectDeviceContext::IndirectDeviceContext(_In_ WDFDEVICE WdfDevice) :
	m_WdfDevice(WdfDevice)
{
	m_Adapter = {};
	for (size_t i = 0; i < MaxVirtualMonitorCount; i++) {
		freeConnectorSlots.push(i);
	}
}

IndirectDeviceContext::~IndirectDeviceContext()
{
}

void IndirectDeviceContext::InitAdapter()
{
	// ==============================
	// TODO: Update the below diagnostic information in accordance with the target hardware. The strings and version
	// numbers are used for telemetry and may be displayed to the user in some situations.
	//
	// This is also where static per-adapter capabilities are determined.
	// ==============================

	IDDCX_ADAPTER_CAPS AdapterCaps = {};
	AdapterCaps.Size = sizeof(AdapterCaps);

	if (IDD_IS_FUNCTION_AVAILABLE(IddCxSwapChainReleaseAndAcquireBuffer2)) {
		AdapterCaps.Flags = IDDCX_ADAPTER_FLAGS_CAN_PROCESS_FP16;
	}

	// Declare basic feature support for the adapter (required)
	AdapterCaps.MaxMonitorsSupported = MaxVirtualMonitorCount;
	AdapterCaps.EndPointDiagnostics.Size = sizeof(AdapterCaps.EndPointDiagnostics);
	AdapterCaps.EndPointDiagnostics.GammaSupport = IDDCX_FEATURE_IMPLEMENTATION_NONE;
	AdapterCaps.EndPointDiagnostics.TransmissionType = IDDCX_TRANSMISSION_TYPE_WIRED_OTHER;

	// Declare your device strings for telemetry (required)
	AdapterCaps.EndPointDiagnostics.pEndPointFriendlyName = L"SudoMaker Virtual Display Adapter";
	AdapterCaps.EndPointDiagnostics.pEndPointManufacturerName = L"SudoMaker";
	AdapterCaps.EndPointDiagnostics.pEndPointModelName = L"SudoVDA";

	// Declare your hardware and firmware versions (required)
	IDDCX_ENDPOINT_VERSION Version = {};
	Version.Size = sizeof(Version);
	Version.MajorVer = 1;
	AdapterCaps.EndPointDiagnostics.pFirmwareVersion = &Version;
	AdapterCaps.EndPointDiagnostics.pHardwareVersion = &Version;

	// Initialize a WDF context that can store a pointer to the device context object
	WDF_OBJECT_ATTRIBUTES Attr;
	WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&Attr, IndirectDeviceContextWrapper);

	IDARG_IN_ADAPTER_INIT AdapterInit = {};
	AdapterInit.WdfDevice = m_WdfDevice;
	AdapterInit.pCaps = &AdapterCaps;
	AdapterInit.ObjectAttributes = &Attr;

	// Start the initialization of the adapter, which will trigger the AdapterFinishInit callback later
	IDARG_OUT_ADAPTER_INIT AdapterInitOut;
	NTSTATUS Status = IddCxAdapterInitAsync(&AdapterInit, &AdapterInitOut);

	if (NT_SUCCESS(Status))
	{
		// Store a reference to the WDF adapter handle
		m_Adapter = AdapterInitOut.AdapterObject;

		// Store the device context object into the WDF object context
		auto* pContext = WdfObjectGet_IndirectDeviceContextWrapper(AdapterInitOut.AdapterObject);
		pContext->pContext = this;
	}
}

void IndirectDeviceContext::SetRenderAdapter(const LUID& AdapterLuid) {
	IDARG_IN_ADAPTERSETRENDERADAPTER inArgs{AdapterLuid};
	IddCxAdapterSetRenderAdapter(m_Adapter, &inArgs);
}

NTSTATUS IndirectDeviceContext::CreateMonitor(IndirectMonitorContext*& pMonitorContext, uint8_t* edidData, const GUID& containerId, const VirtualMonitorMode& preferredMode) {
	// ==============================
	// TODO: In a real driver, the EDID should be retrieved dynamically from a connected physical monitor. The EDIDs
	// provided here are purely for demonstration.
	// Monitor manufacturers are required to correctly fill in physical monitor attributes in order to allow the OS
	// to optimize settings like viewing distance and scale factor. Manufacturers should also use a unique serial
	// number every single device to ensure the OS can tell the monitors apart.
	// ==============================

	WDF_OBJECT_ATTRIBUTES Attr;
	WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&Attr, IndirectMonitorContextWrapper);

	// In the sample driver, we report a monitor right away but a real driver would do this when a monitor connection event occurs
	IDDCX_MONITOR_INFO MonitorInfo = {};
	MonitorInfo.Size = sizeof(MonitorInfo);
	MonitorInfo.MonitorType = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI;
	MonitorInfo.ConnectorIndex = (UINT)freeConnectorSlots.top();

	MonitorInfo.MonitorDescription.Size = sizeof(MonitorInfo.MonitorDescription);
	MonitorInfo.MonitorDescription.Type = IDDCX_MONITOR_DESCRIPTION_TYPE_EDID;
	MonitorInfo.MonitorDescription.DataSize = sizeof(edid_base);
	MonitorInfo.MonitorDescription.pData = edidData;
	MonitorInfo.MonitorContainerId = containerId;

	IDARG_IN_MONITORCREATE MonitorCreate = {};
	MonitorCreate.ObjectAttributes = &Attr;
	MonitorCreate.pMonitorInfo = &MonitorInfo;

	// Create a monitor object with the specified monitor descriptor
	IDARG_OUT_MONITORCREATE MonitorCreateOut;
	NTSTATUS Status = IddCxMonitorCreate(m_Adapter, &MonitorCreate, &MonitorCreateOut);
	if (NT_SUCCESS(Status))
	{
		freeConnectorSlots.pop();
		// Create a new monitor context object and attach it to the Idd monitor object
		auto* pMonitorContextWrapper = WdfObjectGet_IndirectMonitorContextWrapper(MonitorCreateOut.MonitorObject);
		pMonitorContext = new IndirectMonitorContext(MonitorCreateOut.MonitorObject);
		pMonitorContextWrapper->pContext = pMonitorContext;

		pMonitorContext->monitorGuid = containerId;
		pMonitorContext->connectorId = MonitorInfo.ConnectorIndex;
		pMonitorContext->pEdidData = edidData;
		pMonitorContext->preferredMode = preferredMode;
		pMonitorContext->m_Adapter = m_Adapter;

		// Tell the OS that the monitor has been plugged in
		IDARG_OUT_MONITORARRIVAL ArrivalOut;
		Status = IddCxMonitorArrival(MonitorCreateOut.MonitorObject, &ArrivalOut);
		if (NT_SUCCESS(Status)) {
			pMonitorContext->adapterLuid = ArrivalOut.OsAdapterLuid;
			pMonitorContext->targetId = ArrivalOut.OsTargetId;
		}
	} else {
		// Avoid memory leak
		free(edidData);
	}

	return Status;
}

IndirectMonitorContext::IndirectMonitorContext(_In_ IDDCX_MONITOR Monitor) :
	m_Monitor(Monitor)
{
	// Store context for later use
	monitorCtxList.emplace_back(this);
}

IndirectMonitorContext::~IndirectMonitorContext()
{
	m_ProcessingThread.reset();
	if (pEdidData && pEdidData != edid_base) {
		free(pEdidData);
	}
}

IDDCX_MONITOR IndirectMonitorContext::GetMonitor() const {
	return m_Monitor;
}

void IndirectMonitorContext::AssignSwapChain(const IDDCX_MONITOR& MonitorObject, const IDDCX_SWAPCHAIN& SwapChain, const LUID& RenderAdapter, const HANDLE& NewFrameEvent)
{
	m_ProcessingThread.reset();

	auto Device = make_shared<Direct3DDevice>(RenderAdapter);
	if (FAILED(Device->Init()))
	{
		// It's important to delete the swap-chain if D3D initialization fails, so that the OS knows to generate a new
		// swap-chain and try again.
		WdfObjectDelete(SwapChain);
	}
	else
	{
		// Create a new swap-chain processing thread
		m_ProcessingThread.reset(new SwapChainProcessor(SwapChain, Device, NewFrameEvent));

		//create an event to get notified new cursor data
		HANDLE mouseEvent = CreateEventA(
			nullptr, //TODO set proper SECURITY_ATTRIBUTES
			false,
			false,
			nullptr
		);

		if (!mouseEvent)
		{
			//do error handling
			return;
		}

		//set up cursor capabilities
		IDDCX_CURSOR_CAPS cursorInfo = {};
		cursorInfo.Size = sizeof(cursorInfo);
		cursorInfo.ColorXorCursorSupport = IDDCX_XOR_CURSOR_SUPPORT_FULL; //TODO play around with XOR cursors
		cursorInfo.AlphaCursorSupport = true;
		cursorInfo.MaxX = 64; //TODO figure out correct maximum value
		cursorInfo.MaxY = 64; //TODO figure out correct maximum value

		//prepare IddCxMonitorSetupHardwareCursor arguments
		IDARG_IN_SETUP_HWCURSOR hwCursor = {};
		hwCursor.CursorInfo = cursorInfo;
		hwCursor.hNewCursorDataAvailable = mouseEvent; //this event will be called when new cursor data is available

		NTSTATUS Status = IddCxMonitorSetupHardwareCursor(
			MonitorObject, //handle to the monitor we want to enable hardware mouse on
			&hwCursor
		);

		if (FAILED(Status))
		{
			//do error handling
		}
	}
}

void IndirectMonitorContext::UnassignSwapChain()
{
	// Stop processing the last swap-chain
	m_ProcessingThread.reset();
}

#pragma endregion

#pragma region DDI Callbacks

void IndirectDeviceContext::_TestCreateMonitor() {
	auto connectorIndex = freeConnectorSlots.top();
	std::string idx = std::to_string(connectorIndex);
	std::string serialStr = "VDD2408";
	serialStr += idx;
	std::string dispName = "SudoVDD #";
	dispName += idx;
	GUID containerId;
	CoCreateGuid(&containerId);
	uint8_t* edidData = generate_edid(containerId.Data1, serialStr.c_str(), dispName.c_str());

	VirtualMonitorMode mode{3000 + (DWORD)connectorIndex * 2, 2120 + (DWORD)connectorIndex, 120 + (DWORD)connectorIndex};

	IndirectMonitorContext* pContext;
	CreateMonitor(pContext, edidData, containerId, mode);
}

_Use_decl_annotations_
NTSTATUS SudoVDAAdapterInitFinished(IDDCX_ADAPTER AdapterObject, const IDARG_IN_ADAPTER_INIT_FINISHED* pInArgs)
{
	// UNREFERENCED_PARAMETER(AdapterObject);
	// UNREFERENCED_PARAMETER(pInArgs);

	if (NT_SUCCESS(pInArgs->AdapterInitStatus)) {
		if (preferredAdapterChanged) {
			IDARG_IN_ADAPTERSETRENDERADAPTER inArgs{preferredAdapterLuid};
			IddCxAdapterSetRenderAdapter(AdapterObject, &inArgs);
			preferredAdapterChanged = false;
		}
	}

	if (testMode) {
		auto* pDeviceContextWrapper = WdfObjectGet_IndirectDeviceContextWrapper(AdapterObject);
		if (NT_SUCCESS(pInArgs->AdapterInitStatus))
		{
			for (size_t i = 0; i < 3; i++) {
				pDeviceContextWrapper->pContext->_TestCreateMonitor();
			}
		}
	}

	// return STATUS_SUCCESS;
	return pInArgs->AdapterInitStatus;
}

_Use_decl_annotations_
NTSTATUS SudoVDAAdapterCommitModes(IDDCX_ADAPTER AdapterObject, const IDARG_IN_COMMITMODES* pInArgs)
{
	UNREFERENCED_PARAMETER(AdapterObject);
	UNREFERENCED_PARAMETER(pInArgs);

	// For the sample, do nothing when modes are picked - the swap-chain is taken care of by IddCx

	// ==============================
	// TODO: In a real driver, this function would be used to reconfigure the device to commit the new modes. Loop
	// through pInArgs->pPaths and look for IDDCX_PATH_FLAGS_ACTIVE. Any path not active is inactive (e.g. the monitor
	// should be turned off).
	// ==============================

	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAAdapterCommitModes2(
	IDDCX_ADAPTER AdapterObject,
	const IDARG_IN_COMMITMODES2* pInArgs
)
{
	UNREFERENCED_PARAMETER(AdapterObject);
	UNREFERENCED_PARAMETER(pInArgs);

	return STATUS_SUCCESS;
}

// Every mode a display offers, as monitor modes and target modes alike, since the OS offers
// only their intersection and reads the monitor modes once, at arrival. They are the defaults,
// their whole rates pulled into the preferred rate's fractional family (59.94 for 60), then the
// preferred size at each scale factor and rotated a quarter turn, each at the preferred rate and
// twice it. A display is resized in place only within this set: a size outside it takes a new
// display, as no later call can add a monitor mode. A mode without a size yields the defaults.
static vector<VirtualMonitorMode> ModeList(const VirtualMonitorMode& preferred)
{
	vector<VirtualMonitorMode> modes;
	double multiplier = 1;
	if (preferred.VSync) {
		double hz = (double)preferred.VSync / 1000;
		multiplier = hz / round(hz);
		if (multiplier > 1) {
			multiplier = 1;
		}
	}
	for (const auto& mode : s_DefaultModes) {
		auto vsync = mode.VSync;
		if (multiplier != 1 && !(vsync % 1000)) {
			vsync = (DWORD)llround(vsync * multiplier);
		}
		modes.push_back({mode.Width, mode.Height, vsync});
	}
	if (preferred.Width) {
		auto add = [&](DWORD width, DWORD height) {
			modes.push_back({width, height, preferred.VSync});
			modes.push_back({width, height, preferred.VSync * 2});
		};
		for (auto factor : mode_scale_factors) {
			add(preferred.Width * factor / 100, preferred.Height * factor / 100);
		}
		if (preferred.Width != preferred.Height) {
			add(preferred.Height, preferred.Width);
		}
	}
	return modes;
}

// The preferred mode's index in a ModeList: the first scaled entry (factor 100), else the
// second default.
static UINT PreferredModeIndex(const vector<VirtualMonitorMode>& modes)
{
	return modes.size() > std::size(s_DefaultModes) ? (UINT)std::size(s_DefaultModes) : 1;
}

// The preferred mode of the display whose EDID is `edid`, or none. Unlocked for the same reason
// as TargetModesOf: IddCxMonitorArrival parses the description with monitorListOp held.
static VirtualMonitorMode PreferredModeOfEdid(const void* edid)
{
	for (auto* ctx : monitorCtxList) {
		if (memcmp(edid, ctx->pEdidData, sizeof(edid_base)) == 0) {
			return ctx->preferredMode;
		}
	}
	return {};
}

_Use_decl_annotations_
NTSTATUS SudoVDAParseMonitorDescription(const IDARG_IN_PARSEMONITORDESCRIPTION* pInArgs, IDARG_OUT_PARSEMONITORDESCRIPTION* pOutArgs)
{
	if (pInArgs->MonitorDescription.DataSize != sizeof(edid_base))
		return STATUS_INVALID_PARAMETER;
	try {
		auto modes = ModeList(PreferredModeOfEdid(pInArgs->MonitorDescription.pData));
		pOutArgs->MonitorModeBufferOutputCount = (UINT)modes.size();
		pOutArgs->PreferredMonitorModeIdx = PreferredModeIndex(modes);
		if (pInArgs->MonitorModeBufferInputCount < modes.size()) {
			return pInArgs->MonitorModeBufferInputCount > 0 ? STATUS_BUFFER_TOO_SMALL : STATUS_SUCCESS;
		}
		for (size_t i = 0; i < modes.size(); i++) {
			pInArgs->pMonitorModes[i] = CreateIddCxMonitorMode(modes[i].Width, modes[i].Height, modes[i].VSync, IDDCX_MONITOR_MODE_ORIGIN_MONITORDESCRIPTOR);
		}
	} catch (...) {
		return STATUS_NO_MEMORY;
	}
	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAParseMonitorDescription2(
	const IDARG_IN_PARSEMONITORDESCRIPTION2* pInArgs,
	IDARG_OUT_PARSEMONITORDESCRIPTION* pOutArgs
)
{
	if (pInArgs->MonitorDescription.DataSize != sizeof(edid_base))
		return STATUS_INVALID_PARAMETER;
	try {
		auto modes = ModeList(PreferredModeOfEdid(pInArgs->MonitorDescription.pData));
		pOutArgs->MonitorModeBufferOutputCount = (UINT)modes.size();
		pOutArgs->PreferredMonitorModeIdx = PreferredModeIndex(modes);
		if (pInArgs->MonitorModeBufferInputCount < modes.size()) {
			return pInArgs->MonitorModeBufferInputCount > 0 ? STATUS_BUFFER_TOO_SMALL : STATUS_SUCCESS;
		}
		for (size_t i = 0; i < modes.size(); i++) {
			pInArgs->pMonitorModes[i] = CreateIddCxMonitorMode2(modes[i].Width, modes[i].Height, modes[i].VSync, IDDCX_MONITOR_MODE_ORIGIN_MONITORDESCRIPTOR);
		}
	} catch (...) {
		return STATUS_NO_MEMORY;
	}
	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAMonitorGetDefaultModes(IDDCX_MONITOR MonitorObject, const IDARG_IN_GETDEFAULTDESCRIPTIONMODES* pInArgs, IDARG_OUT_GETDEFAULTDESCRIPTIONMODES* pOutArgs)
{
	// ==============================
	// TODO: In a real driver, this function would be called to generate monitor modes for a monitor with no EDID.
	// Drivers should report modes that are guaranteed to be supported by the transport protocol and by nearly all
	// monitors (such 640x480, 800x600, or 1024x768). If the driver has access to monitor modes from a descriptor other
	// than an EDID, those modes would also be reported here.
	// ==============================

	UNREFERENCED_PARAMETER(MonitorObject);

	pOutArgs->DefaultMonitorModeBufferOutputCount = std::size(s_DefaultModes);
	pOutArgs->PreferredMonitorModeIdx = 1;

	if (pInArgs->DefaultMonitorModeBufferInputCount == 0) {
		return STATUS_SUCCESS;
	} else if (pInArgs->DefaultMonitorModeBufferInputCount < pOutArgs->DefaultMonitorModeBufferOutputCount) {
		return STATUS_BUFFER_TOO_SMALL;
	}

	for (DWORD ModeIndex = 0; ModeIndex < std::size(s_DefaultModes); ModeIndex++) {
		pInArgs->pDefaultMonitorModes[ModeIndex] = CreateIddCxMonitorMode(
			s_DefaultModes[ModeIndex].Width,
			s_DefaultModes[ModeIndex].Height,
			s_DefaultModes[ModeIndex].VSync,
			IDDCX_MONITOR_MODE_ORIGIN_DRIVER
		);
	}

	return STATUS_SUCCESS;
}

// The target modes of a display: its preferred mode's list, and the mode it had before the
// last re-mode where that one is not already in it.
static vector<VirtualMonitorMode> TargetModeList(const IndirectMonitorContext* ctx)
{
	auto modes = ModeList(ctx->preferredMode);
	const auto& prev = ctx->previousMode;
	if (prev.Width && std::none_of(modes.begin(), modes.end(), [&](const VirtualMonitorMode& m) {
			return m.Width == prev.Width && m.Height == prev.Height && m.VSync == prev.VSync;
		})) {
		modes.push_back(prev);
	}
	return modes;
}

// Unlocked: IddCx calls the mode queries back from inside IddCxMonitorArrival and
// IddCxMonitorUpdateModes2, which run with monitorListOp held.
static vector<VirtualMonitorMode> TargetModesOf(IDDCX_MONITOR MonitorObject)
{
	return TargetModeList(WdfObjectGet_IndirectMonitorContextWrapper(MonitorObject)->pContext);
}

_Use_decl_annotations_
NTSTATUS SudoVDAMonitorQueryModes(IDDCX_MONITOR MonitorObject, const IDARG_IN_QUERYTARGETMODES* pInArgs, IDARG_OUT_QUERYTARGETMODES* pOutArgs)
{
	try {
		auto modes = TargetModesOf(MonitorObject);
		pOutArgs->TargetModeBufferOutputCount = (UINT)modes.size();
		if (pInArgs->TargetModeBufferInputCount >= modes.size()) {
			for (size_t i = 0; i < modes.size(); i++) {
				pInArgs->pTargetModes[i] = CreateIddCxTargetMode(modes[i].Width, modes[i].Height, modes[i].VSync);
			}
		} else if (pInArgs->TargetModeBufferInputCount != 0) {
			return STATUS_BUFFER_TOO_SMALL;
		}
	} catch (...) {
		return STATUS_NO_MEMORY;
	}
	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAMonitorQueryModes2(IDDCX_MONITOR MonitorObject, const IDARG_IN_QUERYTARGETMODES2* pInArgs, IDARG_OUT_QUERYTARGETMODES* pOutArgs)
{
	try {
		auto modes = TargetModesOf(MonitorObject);
		pOutArgs->TargetModeBufferOutputCount = (UINT)modes.size();
		if (pInArgs->TargetModeBufferInputCount >= modes.size()) {
			for (size_t i = 0; i < modes.size(); i++) {
				pInArgs->pTargetModes[i] = CreateIddCxTargetMode2(modes[i].Width, modes[i].Height, modes[i].VSync);
			}
		} else if (pInArgs->TargetModeBufferInputCount != 0) {
			return STATUS_BUFFER_TOO_SMALL;
		}
	} catch (...) {
		return STATUS_NO_MEMORY;
	}
	return STATUS_SUCCESS;
}

// The monitor `guid` names, or none. The caller holds monitorListOp.
static IndirectMonitorContext* FindMonitor(const GUID& guid)
{
	for (auto* ctx : monitorCtxList) {
		if (ctx->monitorGuid == guid) {
			return ctx;
		}
	}
	return nullptr;
}

// A mode a display may take: 320x240 to 8192x8192 and 1 to 500 Hz (in Hz, or mHz from 1000 up).
static bool ValidMode(UINT width, UINT height, UINT refresh)
{
	UINT hz = refresh >= 1000 ? refresh / 1000 : refresh;
	return width >= 320 && width <= 8192 && height >= 240 && height <= 8192 && hz >= 1 && hz <= 500;
}

_Use_decl_annotations_
NTSTATUS SudoVDAMonitorAssignSwapChain(IDDCX_MONITOR MonitorObject, const IDARG_IN_SETSWAPCHAIN* pInArgs)
{
	auto* pMonitorContextWrapper = WdfObjectGet_IndirectMonitorContextWrapper(MonitorObject);

	if (preferredAdapterChanged) {
		if (memcmp(&pInArgs->RenderAdapterLuid, &preferredAdapterLuid, sizeof(LUID))) {
			IDARG_IN_ADAPTERSETRENDERADAPTER inArgs{preferredAdapterLuid};
			IddCxAdapterSetRenderAdapter(pMonitorContextWrapper->pContext->m_Adapter, &inArgs);
			return STATUS_GRAPHICS_INDIRECT_DISPLAY_ABANDON_SWAPCHAIN;
		}
		preferredAdapterChanged = false;
	}

	try {
		pMonitorContextWrapper->pContext->AssignSwapChain(MonitorObject, pInArgs->hSwapChain, pInArgs->RenderAdapterLuid, pInArgs->hNextSurfaceAvailable);
	} catch (...) {
		return STATUS_NO_MEMORY;
	}
	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAMonitorUnassignSwapChain(IDDCX_MONITOR MonitorObject)
{
	auto* pMonitorContextWrapper = WdfObjectGet_IndirectMonitorContextWrapper(MonitorObject);
	pMonitorContextWrapper->pContext->UnassignSwapChain();
	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAAdapterQueryTargetInfo(
	IDDCX_ADAPTER AdapterObject,
	IDARG_IN_QUERYTARGET_INFO* pInArgs,
	IDARG_OUT_QUERYTARGET_INFO* pOutArgs
)
{
	UNREFERENCED_PARAMETER(AdapterObject);
	UNREFERENCED_PARAMETER(pInArgs);
	pOutArgs->TargetCaps = IDDCX_TARGET_CAPS_HIGH_COLOR_SPACE | IDDCX_TARGET_CAPS_WIDE_COLOR_SPACE;
	pOutArgs->DitheringSupport.Rgb = HDRBITS;

	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAMonitorSetDefaultHdrMetadata(
	IDDCX_MONITOR MonitorObject,
	const IDARG_IN_MONITOR_SET_DEFAULT_HDR_METADATA* pInArgs
)
{
	UNREFERENCED_PARAMETER(MonitorObject);
	UNREFERENCED_PARAMETER(pInArgs);

	return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS SudoVDAMonitorSetGammaRamp(
	IDDCX_MONITOR MonitorObject,
	const IDARG_IN_SET_GAMMARAMP* pInArgs
)
{
	UNREFERENCED_PARAMETER(MonitorObject);
	UNREFERENCED_PARAMETER(pInArgs);

	return STATUS_SUCCESS;
}

#pragma endregion

VOID SudoVDAIoDeviceControl(
	_In_ WDFDEVICE Device,
	_In_ WDFREQUEST Request,
	_In_ size_t OutputBufferLength,
	_In_ size_t InputBufferLength,
	_In_ ULONG IoControlCode
)
{
	// Reset watchdog
	if (IoControlCode != IOCTL_GET_WATCHDOG) {
		watchdogCountdown = watchdogTimeout;
	}

	NTSTATUS Status = STATUS_INVALID_DEVICE_REQUEST;
	size_t bytesReturned = 0;

	// An exception leaving a callback ends the driver's host process, taking every display with it.
	try {
	switch (IoControlCode) {
	case IOCTL_ADD_VIRTUAL_DISPLAY: {
		if (InputBufferLength < sizeof(VIRTUAL_DISPLAY_ADD_PARAMS) || OutputBufferLength < sizeof(VIRTUAL_DISPLAY_ADD_OUT)) {
			Status = STATUS_BUFFER_TOO_SMALL;
			break;
		}

		PVIRTUAL_DISPLAY_ADD_PARAMS params;
		PVIRTUAL_DISPLAY_ADD_OUT output;
		Status = WdfRequestRetrieveInputBuffer(Request, sizeof(VIRTUAL_DISPLAY_ADD_PARAMS), (PVOID*)&params, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}

		Status = WdfRequestRetrieveOutputBuffer(Request, sizeof(VIRTUAL_DISPLAY_ADD_OUT), (PVOID*)&output, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}

		std::lock_guard<std::mutex> lg(monitorListOp);

		// Checked under the lock: two adds racing for the last slot would otherwise both pass,
		// and the loser's CreateMonitor would read the front of an empty queue.
		if (freeConnectorSlots.empty()) {
			Status = STATUS_TOO_MANY_NODES;
			break;
		}

		if (FindMonitor(params->MonitorGuid)) {
			Status = STATUS_OBJECT_NAME_COLLISION;
			break;
		}

		if (ValidMode(params->Width, params->Height, params->RefreshRate)) {
			auto* pDeviceContextWrapper = WdfObjectGet_IndirectDeviceContextWrapper(Device);

			// The name fields are fixed arrays a caller need not terminate.
			char serial[sizeof(params->SerialNumber) + 1] = {};
			char name[sizeof(params->DeviceName) + 1] = {};
			memcpy(serial, params->SerialNumber, sizeof(params->SerialNumber));
			memcpy(name, params->DeviceName, sizeof(params->DeviceName));

			IndirectMonitorContext* pMonitorContext;
			uint8_t* edidData = generate_edid(params->MonitorGuid.Data1, serial, name);
			VirtualMonitorMode preferredMode = {params->Width, params->Height, params->RefreshRate};
			if (preferredMode.VSync < 1000) {
				preferredMode.VSync *= 1000;
			}
			Status = pDeviceContextWrapper->pContext->CreateMonitor(pMonitorContext, edidData, params->MonitorGuid, preferredMode);

			if (!NT_SUCCESS(Status)) {
				break;
			}

			output->AdapterLuid = pMonitorContext->adapterLuid;
			output->TargetId = pMonitorContext->targetId;
			pMonitorContext->owner = WdfRequestGetFileObject(Request);
			bytesReturned = sizeof(VIRTUAL_DISPLAY_ADD_OUT);
		}
		else {
			Status = STATUS_INVALID_PARAMETER;
		}

		break;
	}
	case IOCTL_REMOVE_VIRTUAL_DISPLAY: {
		if (InputBufferLength < sizeof(VIRTUAL_DISPLAY_REMOVE_PARAMS)) {
			Status = STATUS_BUFFER_TOO_SMALL;
			break;
		}

		PVIRTUAL_DISPLAY_REMOVE_PARAMS params;
		Status = WdfRequestRetrieveInputBuffer(Request, sizeof(VIRTUAL_DISPLAY_REMOVE_PARAMS), (PVOID*)&params, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}

		Status = STATUS_NOT_FOUND;

		std::lock_guard<std::mutex> lg(monitorListOp);

		for (auto it = monitorCtxList.begin(); it != monitorCtxList.end(); ++it) {
			auto* ctx = *it;
			if (ctx->monitorGuid == params->MonitorGuid) {
				// Remove the monitor
				freeConnectorSlots.push(ctx->connectorId);
				IddCxMonitorDeparture(ctx->GetMonitor());
				monitorCtxList.erase(it);
				Status = STATUS_SUCCESS;
				break;
			}
		}

		break;
	}
	case IOCTL_SET_DISPLAY_MODE: {
		if (InputBufferLength < sizeof(VIRTUAL_DISPLAY_SET_MODE_PARAMS)) {
			Status = STATUS_BUFFER_TOO_SMALL;
			break;
		}
		PVIRTUAL_DISPLAY_SET_MODE_PARAMS params;
		Status = WdfRequestRetrieveInputBuffer(Request, sizeof(VIRTUAL_DISPLAY_SET_MODE_PARAMS), (PVOID*)&params, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}
		if (!ValidMode(params->Width, params->Height, params->RefreshRate)) {
			Status = STATUS_INVALID_PARAMETER;
			break;
		}
		std::lock_guard<std::mutex> lg(monitorListOp);
		auto* ctx = FindMonitor(params->MonitorGuid);
		if (!ctx) {
			Status = STATUS_NOT_FOUND;
			break;
		}
		if (ctx->owner != WdfRequestGetFileObject(Request)) {
			Status = STATUS_ACCESS_DENIED;
			break;
		}
		VirtualMonitorMode mode = {params->Width, params->Height, params->RefreshRate};
		if (mode.VSync < 1000) {
			mode.VSync *= 1000;
		}
		auto previous = ctx->preferredMode;
		auto before = ctx->previousMode;
		// The mode queries IddCx calls back from inside the update read these unlocked.
		ctx->previousMode = previous;
		ctx->preferredMode = mode;
		auto modes = TargetModeList(ctx);
		if (IDD_IS_FUNCTION_AVAILABLE(IddCxMonitorUpdateModes2)) {
			vector<IDDCX_TARGET_MODE2> targets;
			for (const auto& m : modes) {
				targets.push_back(CreateIddCxTargetMode2(m.Width, m.Height, m.VSync));
			}
			IDARG_IN_UPDATEMODES2 in = {IDDCX_UPDATE_REASON_OTHER, (UINT)targets.size(), targets.data()};
			Status = IddCxMonitorUpdateModes2(ctx->GetMonitor(), &in);
		} else {
			vector<IDDCX_TARGET_MODE> targets;
			for (const auto& m : modes) {
				targets.push_back(CreateIddCxTargetMode(m.Width, m.Height, m.VSync));
			}
			IDARG_IN_UPDATEMODES in = {IDDCX_UPDATE_REASON_OTHER, (UINT)targets.size(), targets.data()};
			Status = IddCxMonitorUpdateModes(ctx->GetMonitor(), &in);
		}
		if (!NT_SUCCESS(Status)) {
			ctx->preferredMode = previous;
			ctx->previousMode = before;
		}
		break;
	}
	case IOCTL_SET_RENDER_ADAPTER: {
		PVIRTUAL_DISPLAY_SET_RENDER_ADAPTER_PARAMS params;
		Status = WdfRequestRetrieveInputBuffer(Request, sizeof(VIRTUAL_DISPLAY_SET_RENDER_ADAPTER_PARAMS), (PVOID*)&params, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}

		auto* pDeviceContextWrapper = WdfObjectGet_IndirectDeviceContextWrapper(Device);

		preferredAdapterLuid = params->AdapterLuid;
		pDeviceContextWrapper->pContext->SetRenderAdapter(params->AdapterLuid);
		preferredAdapterChanged = true;

		break;
	}
	case IOCTL_GET_WATCHDOG: {
		Status = STATUS_SUCCESS;
		PVIRTUAL_DISPLAY_GET_WATCHDOG_OUT output;

		Status = WdfRequestRetrieveOutputBuffer(Request, sizeof(VIRTUAL_DISPLAY_GET_WATCHDOG_OUT), (PVOID*)&output, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}

		output->Timeout = watchdogTimeout;
		output->Countdown = watchdogCountdown;
		bytesReturned = sizeof(VIRTUAL_DISPLAY_GET_WATCHDOG_OUT);
		break;
	}
	case IOCTL_LIST_DISPLAYS: {
		std::lock_guard<std::mutex> lg(monitorListOp);
		size_t needed = monitorCtxList.size() * sizeof(VIRTUAL_DISPLAY_INFO);
		if (needed == 0) {
			Status = STATUS_SUCCESS;
			break;
		}
		if (OutputBufferLength < needed) {
			Status = STATUS_BUFFER_TOO_SMALL;
			break;
		}
		PVIRTUAL_DISPLAY_INFO output;
		Status = WdfRequestRetrieveOutputBuffer(Request, needed, (PVOID*)&output, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}
		WDFFILEOBJECT caller = WdfRequestGetFileObject(Request);
		for (auto* ctx : monitorCtxList) {
			*output++ = {ctx->monitorGuid, ctx->preferredMode.Width, ctx->preferredMode.Height,
				ctx->preferredMode.VSync, ctx->adapterLuid, ctx->targetId, ctx->owner == caller};
		}
		bytesReturned = needed;
		break;
	}
	case IOCTL_DRIVER_PING: {
		Status = STATUS_SUCCESS;
		break;
	}
	case IOCTL_GET_PROTOCOL_VERSION: {
		Status = STATUS_SUCCESS;
		PVIRTUAL_DISPLAY_GET_PROTOCOL_VERSION_OUT output;

		Status = WdfRequestRetrieveOutputBuffer(Request, sizeof(VIRTUAL_DISPLAY_GET_PROTOCOL_VERSION_OUT), (PVOID*)&output, NULL);
		if (!NT_SUCCESS(Status)) {
			break;
		}

		output->Version = VDAProtocolVersion;
		bytesReturned = sizeof(VIRTUAL_DISPLAY_GET_PROTOCOL_VERSION_OUT);
		break;
	}
	default:
		break;
	}
	} catch (...) {
		Status = STATUS_NO_MEMORY;
		bytesReturned = 0;
	}

	WdfRequestCompleteWithInformation(Request, Status, bytesReturned);
}
