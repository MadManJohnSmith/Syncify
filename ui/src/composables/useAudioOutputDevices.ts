import { computed, reactive, ref } from 'vue'
import { playerListOutputDevices, playerSetOutputDevice } from '@/api/player'
import { formatActionError } from '@/composables/useActionError'
import type { AudioOutputDevicesState } from '@/api/types'

export interface DisconnectedSavedDevice {
    id: string
    label: string
}

// Singleton reactive audio output device state shared between player surfaces and Settings.
const audioOutputState = reactive<AudioOutputDevicesState>({
    devices: [],
    selected_device_id: null,
    selected_device_name: null,
    active_device_id: null,
    active_device_name: null,
    using_default: true,
    fallback_reason: null,
})

const isLoadingOutputDevices = ref(false)
const isSwitchingOutputDevice = ref(false)
const outputDeviceError = ref<string | null>(null)

// Monotonic counter prevents stale refresh responses from clobbering newer state.
let stateEpoch = 0

function applyAudioOutputState(next: AudioOutputDevicesState) {
    audioOutputState.devices = Array.isArray(next.devices) ? next.devices.map((d) => ({ ...d })) : []
    audioOutputState.selected_device_id = next.selected_device_id ?? null
    audioOutputState.selected_device_name = next.selected_device_name ?? null
    audioOutputState.active_device_id = next.active_device_id ?? null
    audioOutputState.active_device_name = next.active_device_name ?? null
    audioOutputState.using_default = Boolean(next.using_default)
    audioOutputState.fallback_reason = next.fallback_reason ?? null
}

const devices = computed(() => audioOutputState.devices)
const selectedDeviceId = computed(() => audioOutputState.selected_device_id)
const selectedDeviceName = computed(() => audioOutputState.selected_device_name)
const activeDeviceId = computed(() => audioOutputState.active_device_id)
const activeDeviceName = computed(() => audioOutputState.active_device_name)
const usingDefault = computed(() => audioOutputState.using_default)
const fallbackReason = computed(() => audioOutputState.fallback_reason)

const disconnectedSavedDevice = computed<DisconnectedSavedDevice | null>(() => {
    const savedId = audioOutputState.selected_device_id
    if (!savedId) return null
    const exists = audioOutputState.devices.some((d) => d.id === savedId || d.name === savedId)
    if (exists) return null
    const savedName = audioOutputState.selected_device_name?.trim()
    return {
        id: savedId,
        label: savedName ? `${savedName} (disconnected)` : 'Saved output device (disconnected)',
    }
})

const activeOutputLabel = computed(() => {
    if (isSwitchingOutputDevice.value) return 'Switching…'
    const name = audioOutputState.active_device_name
    if (name) {
        return audioOutputState.using_default ? `${name} (System Default)` : name
    }
    return audioOutputState.using_default ? 'System Default' : 'Unavailable'
})

async function refreshAudioOutputDevices() {
    const requestEpoch = ++stateEpoch
    isLoadingOutputDevices.value = true
    outputDeviceError.value = null
    try {
        const state = await playerListOutputDevices()
        if (state && requestEpoch === stateEpoch) {
            applyAudioOutputState(state)
        }
        return state
    } catch (e) {
        if (requestEpoch === stateEpoch) {
            outputDeviceError.value = formatActionError(e)
        }
        console.error('Failed to refresh audio output devices:', e)
        throw e
    } finally {
        if (requestEpoch === stateEpoch) {
            isLoadingOutputDevices.value = false
        }
    }
}

async function setAudioOutputDevice(deviceId: string | null) {
    const requestEpoch = ++stateEpoch
    const previousId = audioOutputState.selected_device_id
    const previousName = audioOutputState.selected_device_name
    const normalized = deviceId && deviceId.trim() ? deviceId.trim() : null

    audioOutputState.selected_device_id = normalized
    if (normalized === null) {
        audioOutputState.selected_device_name = null
    } else {
        const matched = audioOutputState.devices.find((d) => d.id === normalized || d.name === normalized)
        if (matched) {
            audioOutputState.selected_device_name = matched.name
        }
    }

    isSwitchingOutputDevice.value = true
    outputDeviceError.value = null
    try {
        const updated = await playerSetOutputDevice(normalized)
        if (updated && requestEpoch === stateEpoch) {
            applyAudioOutputState(updated)
        }
        return updated
    } catch (e) {
        if (requestEpoch === stateEpoch) {
            audioOutputState.selected_device_id = previousId
            audioOutputState.selected_device_name = previousName
            outputDeviceError.value = formatActionError(e)
        }
        console.error('Failed to switch audio output device:', e)
        throw e
    } finally {
        if (requestEpoch === stateEpoch) {
            isSwitchingOutputDevice.value = false
        }
    }
}

export function useAudioOutputDevices() {
    return {
        // Reactive state
        audioOutputState,
        devices,
        selectedDeviceId,
        selectedDeviceName,
        activeDeviceId,
        activeDeviceName,
        usingDefault,
        fallbackReason,
        disconnectedSavedDevice,
        activeOutputLabel,
        isLoadingOutputDevices,
        isSwitchingOutputDevice,
        outputDeviceError,

        // Actions
        applyAudioOutputState,
        refreshAudioOutputDevices,
        setAudioOutputDevice,
    }
}
