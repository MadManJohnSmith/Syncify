<template>
  <div>
    <!-- #800: sin oferta (device code con SYNCIFY_TIDAL_DEVICE_LOGIN=1) Tidal termina solo. -->
    <p
      v-if="!offered"
      data-testid="login-browser-hint-tidal"
      class="mt-2 text-xs text-ink-2"
    >
      Finish signing in on the TIDAL page that just opened. Syncify completes the connection by itself.
    </p>
    <!-- #546/#800: el login PKCE se abre en el navegador del sistema y se termina pegando la dirección final -->
    <div
      v-else-if="link"
      class="mt-3 space-y-2 text-xs text-ink-2"
      data-testid="tidal-login-browser"
    >
      <p>
        Syncify opened the TIDAL sign-in in your browser. If it did not open, use the button
        below. After signing in you land on a page that says
        “Page not found”: that is expected. Copy its address (it starts with
        <code>https://tidal.com/android/login/auth</code>) and paste it below.
        Adding a second Tidal account? Open the link in a private window, or the browser may
        sign you in as the account it already has.
      </p>
      <button
        type="button"
        class="min-h-8 px-3 py-1 rounded bg-accent text-on-accent hover:bg-accent-hover"
        data-testid="tidal-login-open-browser"
        @click="openInBrowser"
      >
        Open in my browser
      </button>
      <div class="flex gap-2">
        <input
          :value="link"
          readonly
          aria-label="Tidal sign-in link"
          class="flex-1 min-w-0 min-h-8 px-2 py-1 rounded bg-elevated text-ink"
          data-testid="tidal-login-link"
        >
        <button
          type="button"
          class="min-h-8 px-3 py-1 rounded border border-line-control hover:bg-elevated"
          data-testid="tidal-login-copy"
          @click="copyLink"
        >
          Copy
        </button>
      </div>
      <div>
        <div class="flex gap-2">
          <input
            v-model="redirectInput"
            aria-label="Address after signing in"
            :aria-invalid="redirectField.ariaInvalid.value"
            :aria-describedby="redirectField.describedBy.value"
            placeholder="https://tidal.com/android/login/auth?code=…"
            class="flex-1 min-w-0 min-h-8 px-2 py-1 rounded bg-elevated text-ink"
            data-testid="tidal-login-redirect"
          >
          <button
            type="button"
            :disabled="!redirectInput.trim()"
            class="min-h-8 px-3 py-1 rounded bg-accent text-on-accent hover:bg-accent-hover disabled:opacity-50"
            data-testid="tidal-login-submit"
            @click="submitRedirect"
          >
            Finish
          </button>
        </div>
        <div aria-live="assertive" aria-atomic="true">
          <p v-if="redirectError" :id="redirectField.errorId.value" class="mt-2 text-error" role="alert">{{ redirectError }}</p>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
/**
 * Panel del login PKCE de Tidal (#546, #800): el backend abre la URL de
 * autorización en el navegador del sistema; aquí se muestra el enlace («Open in
 * my browser», «Copy») y el campo para pegar la dirección final con «Finish».
 * Lo usan Cuentas y Ajustes › Servicios: ambas lanzan `start_account_login`.
 */
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { accountsApi } from '@/api/accounts'
import { TauriEvents } from '@/api/tauri'
import { useToast } from '@/composables/useToast'
import { formatActionError } from '@/composables/useActionError'
import { useFieldError } from '@/composables/useFieldError'
import { copyText } from '@/utils/clipboard'
import { nextFormId } from '@/utils/formId'

const props = defineProps<{ profileKey: string }>()

const toast = useToast()
const link = ref<string | null>(null)
const redirectInput = ref('')
const redirectError = ref<string | null>(null)
const redirectField = useFieldError({
  fieldId: nextFormId('tidal-login-redirect'),
  error: redirectError,
})
/** El backend ofrece el pegado de la dirección (sin ventana propia: de inmediato). */
const offered = ref(false)

let disposed = false
let unlistenFallback: UnlistenFn | null = null

// Conserva el mensaje del IPC, pero nunca pinta URLs ni credenciales.
function safeError(error: unknown): string {
  const message = formatActionError(error, 'Unknown error')
  return message
    .replace(/https?:\/\/\S+/gi, '[URL hidden]')
    .replace(/\b(?:Bearer\s+|access_token\s*[=:]\s*|refresh_token\s*[=:]\s*|client_secret\s*[=:]\s*)\S+/gi, '[credential hidden]')
    .slice(0, 300)
}

async function loadLink() {
  // El backend registra el enlace un instante después de `start_account_login`:
  // unos reintentos cortos mientras el panel siga montado.
  for (let i = 0; i < 15 && !disposed; i++) {
    try {
      const value = await accountsApi.getTidalLoginLink(props.profileKey)
      if (!disposed) link.value = value
      return
    } catch {
      await new Promise(resolve => setTimeout(resolve, 300))
    }
  }
  // Sin enlace (device code con SYNCIFY_TIDAL_DEVICE_LOGIN=1): no hay nada que mostrar.
}

async function openInBrowser() {
  redirectError.value = null
  try {
    await accountsApi.openTidalLoginInBrowser(props.profileKey)
  } catch (e) {
    if (!disposed) {
      redirectError.value = `Could not open the browser: ${safeError(e)}. Copy the link below and open it by hand.`
    }
  }
}

async function copyLink() {
  if (!link.value) return
  try {
    await copyText(link.value)
    toast.success('Tidal sign-in link copied')
  } catch {
    toast.error('Could not copy: select the link and copy it by hand')
  }
}

async function submitRedirect() {
  redirectError.value = null
  try {
    await accountsApi.submitTidalLoginRedirect(props.profileKey, redirectInput.value)
  } catch (e) {
    if (!disposed) redirectError.value = safeError(e)
  }
}

onMounted(() => {
  void loadLink()
  void listen<{ profile_key?: string }>(TauriEvents.ACCOUNT_LOGIN_FALLBACK, event => {
    if (event?.payload?.profile_key && event.payload.profile_key !== props.profileKey) return
    offered.value = true
  }).then(async unlisten => {
    if (disposed) {
      unlisten()
      return
    }
    unlistenFallback = unlisten
    // La oferta pudo salir antes de escuchar y no se repite: con el oyente ya
    // puesto, preguntar al backend no deja hueco.
    const value = await accountsApi.isTidalFallbackOffered(props.profileKey).catch(() => false)
    if (value === true && !disposed) offered.value = true
  })
})

onBeforeUnmount(() => {
  disposed = true
  unlistenFallback?.()
  unlistenFallback = null
})
</script>
