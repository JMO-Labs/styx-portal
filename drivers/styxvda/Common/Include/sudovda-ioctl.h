#pragma once

#include <windows.h>

#ifdef __cplusplus
namespace SUDOVDA
{
#endif

#define IOCTL_ADD_VIRTUAL_DISPLAY CTL_CODE(FILE_DEVICE_UNKNOWN, 0x800, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_REMOVE_VIRTUAL_DISPLAY CTL_CODE(FILE_DEVICE_UNKNOWN, 0x801, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_SET_RENDER_ADAPTER CTL_CODE(FILE_DEVICE_UNKNOWN, 0x802, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_GET_WATCHDOG CTL_CODE(FILE_DEVICE_UNKNOWN, 0x803, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_LIST_DISPLAYS CTL_CODE(FILE_DEVICE_UNKNOWN, 0x805, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_SET_DISPLAY_MODE CTL_CODE(FILE_DEVICE_UNKNOWN, 0x806, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_DRIVER_PING CTL_CODE(FILE_DEVICE_UNKNOWN, 0x888, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_GET_PROTOCOL_VERSION CTL_CODE(FILE_DEVICE_UNKNOWN, 0x8FF, METHOD_BUFFERED, FILE_ANY_ACCESS)

typedef struct _SUVDA_PROTOCAL_VERSION {
	uint8_t Major;
	uint8_t Minor;
	uint8_t Incremental;
	bool TestBuild;
} SUVDA_PROTOCAL_VERSION, * PSUVDA_PROTOCAL_VERSION;

// Please update the version after ioctl changed
static const SUVDA_PROTOCAL_VERSION VDAProtocolVersion = { 0, 6, 0, false };

static const char* SUVDA_HARDWARE_ID = "root\\styx\\styxvda";

// DO NOT CHANGE
// {4d36e968-e325-11ce-bfc1-08002be10318}
static const GUID SUVDA_CLASS_GUID = { 0x4d36e968, 0xe325, 0x11ce, { 0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18 } };
// {fcdf1874-76af-4060-8c38-be0adcf6ae09} (Styx fork; upstream SudoVDA keeps its own)
static const GUID SUVDA_INTERFACE_GUID = { 0xfcdf1874, 0x76af, 0x4060, { 0x8c, 0x38, 0xbe, 0x0a, 0xdc, 0xf6, 0xae, 0x09 } };

// A display offers its own size, that size scaled and rotated a quarter turn, and the defaults,
// each at its rate and twice it; any of them is set in place with ChangeDisplaySettingsEx. A
// size outside that set takes a new display: Windows reads a monitor's modes once, at arrival.
typedef struct _VIRTUAL_DISPLAY_ADD_PARAMS {
	UINT Width;
	UINT Height;
	UINT RefreshRate;
	GUID MonitorGuid;
	CHAR DeviceName[14];
	CHAR SerialNumber[14];
} VIRTUAL_DISPLAY_ADD_PARAMS, * PVIRTUAL_DISPLAY_ADD_PARAMS;

// One display IOCTL_LIST_DISPLAYS reports; the output buffer is an array of them, and a buffer
// too small for every display fails with STATUS_BUFFER_TOO_SMALL. RefreshRate is in mHz.
// Owned is nonzero where the handle that asked added the display. A display goes away when
// the handle that added it closes, so a crashed client leaves none behind.
typedef struct _VIRTUAL_DISPLAY_INFO {
	GUID MonitorGuid;
	UINT Width;
	UINT Height;
	UINT RefreshRate;
	LUID AdapterLuid;
	UINT TargetId;
	UINT Owned;
} VIRTUAL_DISPLAY_INFO, * PVIRTUAL_DISPLAY_INFO;

typedef struct _VIRTUAL_DISPLAY_REMOVE_PARAMS {
	GUID MonitorGuid;
} VIRTUAL_DISPLAY_REMOVE_PARAMS, * PVIRTUAL_DISPLAY_REMOVE_PARAMS;

// Give an owned display a new preferred mode in place: its target modes become the ones a display
// added at that mode offers (IddCxMonitorUpdateModes2), and the caller then sets the mode.
// RefreshRate is in Hz, or mHz from 1000 up, as for IOCTL_ADD_VIRTUAL_DISPLAY.
typedef struct _VIRTUAL_DISPLAY_SET_MODE_PARAMS {
	GUID MonitorGuid;
	UINT Width;
	UINT Height;
	UINT RefreshRate;
} VIRTUAL_DISPLAY_SET_MODE_PARAMS, * PVIRTUAL_DISPLAY_SET_MODE_PARAMS;

typedef struct _VIRTUAL_DISPLAY_ADD_OUT {
	LUID AdapterLuid;
	UINT TargetId;
} VIRTUAL_DISPLAY_ADD_OUT, * PVIRTUAL_DISPLAY_ADD_OUT;

typedef struct _VIRTUAL_DISPLAY_SET_RENDER_ADAPTER_PARAMS {
	LUID AdapterLuid;
} VIRTUAL_DISPLAY_SET_RENDER_ADAPTER_PARAMS, * PVIRTUAL_DISPLAY_SET_RENDER_ADAPTER_PARAMS;

typedef struct _VIRTUAL_DISPLAY_GET_WATCHDOG_OUT {
	UINT Timeout;
	UINT Countdown;
} VIRTUAL_DISPLAY_GET_WATCHDOG_OUT, * PVIRTUAL_DISPLAY_GET_WATCHDOG_OUT;

typedef struct _VIRTUAL_DISPLAY_GET_PROTOCOL_VERSION_OUT {
	SUVDA_PROTOCAL_VERSION Version;
} VIRTUAL_DISPLAY_GET_PROTOCOL_VERSION_OUT, * PVIRTUAL_DISPLAY_GET_PROTOCOL_VERSION_OUT;

#ifdef __cplusplus
} // namespace SUDOVDA
#endif