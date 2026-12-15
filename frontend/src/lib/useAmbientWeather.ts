import { useCallback, useEffect, useRef, useState } from "react";

const WEATHER_CONFIG_KEY = "jarvis.cockpit.weather.v1";
const WEATHER_CACHE_KEY = "jarvis.cockpit.weather.cache.v1";
const WEATHER_CACHE_TTL_MS = 45 * 60 * 1000;
const WEATHER_TIMEOUT_MS = 2500;

export interface AmbientWeatherConfig {
  enabled: boolean;
  city: string;
}

export interface AmbientWeatherData {
  city: string;
  tempC: number;
  apparentC: number | null;
  code: number;
  condition: string;
  fetchedAt: number;
}

interface StoredWeatherCache {
  query: string;
  data: AmbientWeatherData;
}

export interface AmbientWeatherState {
  enabled: boolean;
  city: string;
  weather: AmbientWeatherData | null;
  updateWeather: (enabled: boolean, city: string) => void;
}

function loadWeatherConfig(): AmbientWeatherConfig {
  try {
    const raw = window.localStorage.getItem(WEATHER_CONFIG_KEY);
    if (!raw) return { enabled: false, city: "" };
    const parsed = JSON.parse(raw) as Partial<AmbientWeatherConfig>;
    return {
      enabled: Boolean(parsed.enabled),
      city: typeof parsed.city === "string" ? parsed.city.trim() : "",
    };
  } catch {
    return { enabled: false, city: "" };
  }
}

function saveWeatherConfig(cfg: AmbientWeatherConfig): void {
  try {
    window.localStorage.setItem(WEATHER_CONFIG_KEY, JSON.stringify(cfg));
  } catch {
    // Ignore storage quota errors
  }
}

function readWeatherCache(query: string): AmbientWeatherData | null {
  try {
    const raw = window.localStorage.getItem(WEATHER_CACHE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as StoredWeatherCache;
    if (
      !parsed ||
      typeof parsed.query !== "string" ||
      parsed.query.toLowerCase() !== query.toLowerCase() ||
      !parsed.data ||
      typeof parsed.data.fetchedAt !== "number"
    ) {
      return null;
    }
    if (Date.now() - parsed.data.fetchedAt > WEATHER_CACHE_TTL_MS) {
      return null;
    }
    return parsed.data;
  } catch {
    return null;
  }
}

function writeWeatherCache(query: string, data: AmbientWeatherData): void {
  try {
    const payload: StoredWeatherCache = { query, data };
    window.localStorage.setItem(WEATHER_CACHE_KEY, JSON.stringify(payload));
  } catch {
    // Ignore storage quota errors
  }
}

function describeWmoCode(code: number): string {
  if (code === 0) return "晴朗";
  if (code === 1) return "晴间少云";
  if (code === 2) return "多云";
  if (code === 3) return "阴";
  if (code === 45 || code === 48) return "有雾";
  if (code === 51 || code === 53 || code === 55) return "细雨";
  if (code === 56 || code === 57) return "冻毛毛雨";
  if (code === 61) return "小雨";
  if (code === 63) return "中雨";
  if (code === 65) return "大雨";
  if (code === 66 || code === 67) return "冻雨";
  if (code === 71) return "小雪";
  if (code === 73) return "中雪";
  if (code === 75) return "大雪";
  if (code === 77) return "阵雪";
  if (code === 80 || code === 81 || code === 82) return "阵雨";
  if (code === 85 || code === 86) return "阵雪";
  if (code === 95 || code === 96 || code === 99) return "雷阵雨";
  return "局部多云";
}

async function fetchJsonWithTimeout<T>(url: string, timeoutMs: number, signal?: AbortSignal): Promise<T | null> {
  const controller = new AbortController();
  const onParentAbort = () => controller.abort();
  if (signal) {
    if (signal.aborted) return null;
    signal.addEventListener("abort", onParentAbort, { once: true });
  }
  const timer = window.setTimeout(() => controller.abort(), timeoutMs);
  try {
    const res = await fetch(url, {
      method: "GET",
      headers: { Accept: "application/json" },
      signal: controller.signal,
      cache: "no-store",
    });
    if (!res.ok) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  } finally {
    window.clearTimeout(timer);
    if (signal) signal.removeEventListener("abort", onParentAbort);
  }
}

/**
 * Zero-privacy ambient weather hook:
 * - Off by default; never calls navigator.geolocation.
 * - Only queries Open-Meteo when explicitly enabled with a user-provided city.
 * - Caches locally for 45 minutes and silently degrades to null on timeout (2500ms) or offline.
 */
export function useAmbientWeather(): AmbientWeatherState {
  const [cfg, setCfg] = useState<AmbientWeatherConfig>(() => loadWeatherConfig());
  const [weather, setWeather] = useState<AmbientWeatherData | null>(() => {
    const initial = loadWeatherConfig();
    if (!initial.enabled || !initial.city) return null;
    return readWeatherCache(initial.city);
  });
  const reqSeqRef = useRef(0);

  const updateWeather = useCallback((enabled: boolean, city: string) => {
    const next: AmbientWeatherConfig = {
      enabled,
      city: city.trim(),
    };
    setCfg(next);
    saveWeatherConfig(next);
    if (!next.enabled || !next.city) {
      setWeather(null);
    }
  }, []);

  useEffect(() => {
    const trimmedCity = cfg.city.trim();
    if (!cfg.enabled || !trimmedCity) {
      setWeather(null);
      return;
    }

    const cached = readWeatherCache(trimmedCity);
    if (cached) {
      setWeather(cached);
      return;
    }

    const seq = ++reqSeqRef.current;
    const controller = new AbortController();

    const run = async () => {
      const geoUrl = `https://geocoding-api.open-meteo.com/v1/search?name=${encodeURIComponent(
        trimmedCity
      )}&count=1&language=zh&format=json`;
      const geo = await fetchJsonWithTimeout<{
        results?: Array<{ name?: string; latitude?: number; longitude?: number }>;
      }>(geoUrl, WEATHER_TIMEOUT_MS, controller.signal);

      if (seq !== reqSeqRef.current || controller.signal.aborted) return;
      const first = geo?.results?.[0];
      if (
        !first ||
        typeof first.latitude !== "number" ||
        typeof first.longitude !== "number"
      ) {
        setWeather(null);
        return;
      }

      const forecastUrl = `https://api.open-meteo.com/v1/forecast?latitude=${first.latitude}&longitude=${first.longitude}&current=temperature_2m,apparent_temperature,weather_code&timezone=auto`;
      const forecast = await fetchJsonWithTimeout<{
        current?: {
          temperature_2m?: number;
          apparent_temperature?: number;
          weather_code?: number;
        };
      }>(forecastUrl, WEATHER_TIMEOUT_MS, controller.signal);

      if (seq !== reqSeqRef.current || controller.signal.aborted) return;
      const cur = forecast?.current;
      if (!cur || typeof cur.temperature_2m !== "number") {
        setWeather(null);
        return;
      }

      const code = typeof cur.weather_code === "number" ? cur.weather_code : 0;
      const data: AmbientWeatherData = {
        city: trimmedCity,
        tempC: cur.temperature_2m,
        apparentC: typeof cur.apparent_temperature === "number" ? cur.apparent_temperature : null,
        code,
        condition: describeWmoCode(code),
        fetchedAt: Date.now(),
      };
      writeWeatherCache(trimmedCity, data);
      setWeather(data);
    };

    void run();

    return () => {
      controller.abort();
    };
  }, [cfg.city, cfg.enabled]);

  return {
    enabled: cfg.enabled,
    city: cfg.city,
    weather,
    updateWeather,
  };
}
