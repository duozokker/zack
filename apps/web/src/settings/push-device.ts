import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { op, opQuery } from "../lib/api";

export function pushSupport() {
  const appleMobile =
    /iPhone|iPad|iPod/.test(navigator.userAgent) ||
    (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  if (
    appleMobile &&
    !matchMedia("(display-mode: standalone)").matches &&
    !("standalone" in navigator && navigator.standalone === true)
  )
    return "install";
  return window.isSecureContext &&
    "PushManager" in window &&
    "Notification" in window &&
    "serviceWorker" in navigator
    ? "supported"
    : "unsupported";
}

const noSubscription = () => () => {};
export const pushDevicesQuery = opQuery("push.list", {});

export async function localPushSubscription() {
  if (pushSupport() !== "supported") return null;
  const registration = await navigator.serviceWorker.getRegistration();
  return (await registration?.pushManager.getSubscription()) ?? null;
}

async function subscriptionFingerprint(subscription: PushSubscription) {
  const bytes = new TextEncoder().encode(subscription.endpoint);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
}

export const localPushQuery = {
  queryKey: ["push", "local"] as const,
  queryFn: async () => {
    const subscription = await localPushSubscription();
    return subscription ? subscriptionFingerprint(subscription) : null;
  },
  staleTime: 0,
};

export function usePushDevices(hintOnly = false) {
  const support = useSyncExternalStore(noSubscription, pushSupport, () => null);
  const list = useQuery({
    ...pushDevicesQuery,
    enabled: support !== null && (!hintOnly || support === "supported"),
  });
  const local = useQuery({
    ...localPushQuery,
    enabled: support === "supported",
  });
  const current = list.data?.devices.find(
    (device) => device.fingerprint === local.data,
  );
  return { support, list, local, current };
}

function browserLabel() {
  const ua = navigator.userAgent;
  const browser = /Edg[Ai]?(?:OS)?\//.test(ua)
    ? "Edge"
    : /Firefox|FxiOS/.test(ua)
      ? "Firefox"
      : /Chrome|CriOS/.test(ua)
        ? "Chrome"
        : /Safari/.test(ua)
          ? "Safari"
          : "Browser";
  const platform = /iPhone/.test(ua)
    ? "iPhone"
    : /iPad/.test(ua) ||
        (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
      ? "iPad"
      : /Android/.test(ua)
        ? "Android"
        : /Macintosh/.test(ua)
          ? "Mac"
          : /Windows/.test(ua)
            ? "Windows"
            : "Linux";
  return `${browser} · ${platform}`;
}

export async function enablePush(publicKey: string) {
  const permission = Notification.permission;
  if (permission !== "granted") return permission;

  const registration = await navigator.serviceWorker.ready;
  // A stale local subscription can belong to a prior Zack sign-in or VAPID key.
  const existing = await registration.pushManager.getSubscription();
  if (existing) await existing.unsubscribe();
  const subscription = await registration.pushManager.subscribe({
    userVisibleOnly: true,
    applicationServerKey: Uint8Array.from(
      atob(publicKey.replace(/-/g, "+").replace(/_/g, "/")),
      (byte) => byte.charCodeAt(0),
    ),
  });
  try {
    const { p256dh, auth } = subscription.toJSON().keys ?? {};
    if (!p256dh || !auth) throw new Error("Missing browser subscription keys.");
    const device = await op("push.subscribe", {
      endpoint: subscription.endpoint,
      p256dh,
      auth,
      device: browserLabel(),
    });
    rememberDevice(device.id);
  } catch (error) {
    await subscription.unsubscribe().catch(() => undefined);
    throw error;
  }
  return permission;
}

export async function clearPushDevice(subscription: PushSubscription) {
  try {
    localStorage.removeItem(rememberedDevice);
  } catch {
    /* Storage is optional. */
  }
  await subscription.unsubscribe();
  const registration = await navigator.serviceWorker.getRegistration();
  const notifications = await registration?.getNotifications();
  for (const notification of notifications ?? []) notification.close();
  await navigator.clearAppBadge?.().catch(() => undefined);
}

export async function removeLocalPushOnSignOut() {
  const subscription = await localPushSubscription();
  if (!subscription) return;
  await Promise.allSettled([
    clearPushDevice(subscription),
    (async () => {
      const fingerprint = await subscriptionFingerprint(subscription);
      const { devices } = await op("push.list", {});
      const device = devices.find((row) => row.fingerprint === fingerprint);
      if (device) await op("push.unsubscribe", { id: device.id });
    })(),
  ]);
}

// Remember consent for this browser only while the matching server device remains active.
const rememberedDevice = "zack-push-device";

function rememberDevice(id: string) {
  try {
    localStorage.setItem(rememberedDevice, id);
  } catch {
    // Browser storage can be unavailable in private mode.
  }
}

export async function renewPushOnLaunch() {
  if (
    !matchMedia("(display-mode: standalone)").matches ||
    pushSupport() !== "supported" ||
    Notification.permission !== "granted"
  )
    return;
  const { devices, publicKey } = await op("push.list", {});
  if (!publicKey) return;
  const subscription = await localPushSubscription();
  if (subscription) {
    const fingerprint = await subscriptionFingerprint(subscription);
    const device = devices.find((row) => row.fingerprint === fingerprint);
    if (device) {
      rememberDevice(device.id);
      if (
        subscription.expirationTime === null ||
        subscription.expirationTime > Date.now()
      )
        return;
    } else return;
  }
  const id = localStorage.getItem(rememberedDevice);
  if (!id || !devices.some((row) => row.id === id)) return;
  await enablePush(publicKey);
  const replacement = localStorage.getItem(rememberedDevice);
  if (replacement && replacement !== id) await op("push.unsubscribe", { id });
}
