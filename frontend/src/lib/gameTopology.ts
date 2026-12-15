import type { CpuAffinityPolicy, CpuTopologyInfo, LogicalCpuInfo } from "../types/protocol";

// The shared IPC client parses JSON numbers before handing them to this page.
// Never reconstruct a u64 from an already rounded Number.
type Mask = number | bigint;

function exactMask(mask: Mask): bigint | null {
  if (typeof mask === "number" && !Number.isSafeInteger(mask)) return null;
  return BigInt(mask);
}

export const CPU_POLICY_META: Record<CpuAffinityPolicy, { label: string; short: string; desc: string }> = {
  all_cores: { label: "全核 AllCores", short: "全核", desc: "游戏可调度全部逻辑线程" },
  physical_no_smt: {
    label: "纯物理核 NoSMT",
    short: "纯物理核",
    desc: "每个物理核只保留首个线程，避开 SMT 兄弟线程争抢",
  },
  p_cores_only: {
    label: "仅 P 核",
    short: "仅 P 核",
    desc: "只使用性能核，避开能效核（E 核）",
  },
  primary_ccd_only: {
    label: "主 CCD 域",
    short: "主 CCD",
    desc: "锁定首个 L3 缓存域，避免跨 CCD 延迟",
  },
  custom_mask: { label: "自定义掩码", short: "自定义", desc: "按十六进制掩码精确指定线程" },
};

export const PREVIEW_POLICIES: CpuAffinityPolicy[] = [
  "all_cores",
  "physical_no_smt",
  "p_cores_only",
  "primary_ccd_only",
];

export function maskHas(mask: Mask, logicalId: number): boolean {
  if (!Number.isInteger(logicalId) || logicalId < 0 || logicalId >= 64) return false;
  return ((exactMask(mask) ?? 0n) & (1n << BigInt(logicalId))) !== 0n;
}

function maskOf(cores: LogicalCpuInfo[]): bigint {
  let mask = 0n;
  for (const { logical_id: id } of cores) {
    if (Number.isInteger(id) && id >= 0 && id < 64) mask |= 1n << BigInt(id);
  }
  return mask;
}

/** Mirror of the daemon's policy → mask rule set, used for previews and the demo engine. */
export function computePolicyMaskExact(
  topology: CpuTopologyInfo,
  policy: CpuAffinityPolicy,
  customMask: Mask | null = null
): bigint {
  const cores = topology.cores;
  const all = maskOf(cores);
  switch (policy) {
    case "physical_no_smt": {
      const picked = maskOf(cores.filter((c) => !c.is_smt_sibling));
      return picked || all;
    }
    case "p_cores_only": {
      if (!topology.has_hybrid_cores) return all;
      const picked = maskOf(cores.filter((c) => c.kind === "performance"));
      return picked || all;
    }
    case "primary_ccd_only": {
      if (topology.ccd_count <= 1) return all;
      const primary = Math.min(...cores.map((c) => c.ccd_index));
      const picked = maskOf(cores.filter((c) => c.ccd_index === primary));
      return picked || all;
    }
    case "custom_mask": {
      const value = customMask === null ? null : exactMask(customMask);
      return value && value > 0n && (value & all) === value ? value : 0n;
    }
    default:
      return all;
  }
}

// The demo engine passes a numeric profile field and needs a numeric session.
// All topology previews and parsed hexadecimal inputs stay in BigInt.
export function computePolicyMask(
  topology: CpuTopologyInfo,
  policy: CpuAffinityPolicy,
  customMask: number | null
): number;
export function computePolicyMask(
  topology: CpuTopologyInfo,
  policy: CpuAffinityPolicy,
  customMask?: bigint
): bigint;
export function computePolicyMask(
  topology: CpuTopologyInfo,
  policy: CpuAffinityPolicy,
  customMask: Mask | null
): Mask;
export function computePolicyMask(
  topology: CpuTopologyInfo,
  policy: CpuAffinityPolicy,
  customMask?: Mask | null
): Mask {
  const value = computePolicyMaskExact(topology, policy, customMask);
  if (customMask === undefined || typeof customMask === "bigint") return value;
  if (value > BigInt(Number.MAX_SAFE_INTEGER)) throw new RangeError("演示引擎不支持高位掩码");
  return Number(value);
}

export function maskCount(mask: Mask, topology: CpuTopologyInfo): number {
  return topology.cores.filter((c) => maskHas(mask, c.logical_id)).length;
}

export function formatMaskHex(mask: Mask, logicalCount: number): string {
  const exact = exactMask(mask);
  if (exact === null) return "掩码精度未知";
  const digits = Math.max(4, Math.ceil(Math.max(1, logicalCount) / 4));
  return `0x${exact.toString(16).toUpperCase().padStart(digits, "0")}`;
}

/** Parse "0xFF00" / "ff00" into a mask; returns null when invalid or empty. */
export function parseMaskHex(text: string): bigint | null {
  const cleaned = text.trim().replace(/^0x/i, "");
  if (!/^[0-9a-f]{1,16}$/i.test(cleaned)) return null;
  const value = BigInt("0x" + cleaned);
  return value > 0n ? value : null;
}

/** Whether a policy is meaningful on this CPU (e.g. P-core only needs hybrid cores). */
export function policyApplicable(topology: CpuTopologyInfo, policy: CpuAffinityPolicy): boolean {
  if (policy === "p_cores_only") return topology.has_hybrid_cores;
  if (policy === "primary_ccd_only") return topology.ccd_count > 1;
  if (policy === "physical_no_smt") return topology.cores.some((c) => c.is_smt_sibling);
  return true;
}
