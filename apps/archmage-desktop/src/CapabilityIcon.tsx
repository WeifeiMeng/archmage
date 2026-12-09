import { Box, ChartNoAxesColumn, Code2, Compass, FileText, Lightbulb, Search, ShieldCheck, Terminal, TestTube2, WandSparkles } from "lucide-react";
import { isBuiltInCapability, type BuiltInCapabilityKey, type CapabilityKey } from "./model";

export const capabilityIconPresets = {
  wand: { label: "魔杖", Icon: WandSparkles },
  code: { label: "代码", Icon: Code2 },
  flask: { label: "实验", Icon: TestTube2 },
  shield: { label: "盾牌", Icon: ShieldCheck },
  compass: { label: "指南针", Icon: Compass },
  search: { label: "搜索", Icon: Search },
  file: { label: "文档", Icon: FileText },
  terminal: { label: "终端", Icon: Terminal },
  chart: { label: "图表", Icon: ChartNoAxesColumn },
  lightbulb: { label: "灵感", Icon: Lightbulb },
} as const;

type Preset = keyof typeof capabilityIconPresets;
export type CapabilityIconId = "default" | Preset;

const roleIcons: Record<BuiltInCapabilityKey, Preset> = {
  designer: "wand",
  coder: "code",
  tester: "flask",
  reviewer: "shield",
};

export function CapabilityIcon({ capability, icon, size = 16 }: {
  capability?: CapabilityKey;
  icon?: CapabilityIconId;
  size?: number;
}) {
  const preset = icon && icon !== "default" && Object.hasOwn(capabilityIconPresets, icon)
    ? icon : capability && isBuiltInCapability(capability) && roleIcons[capability];
  const Icon = preset ? capabilityIconPresets[preset].Icon : Box;
  return <Icon size={size} aria-hidden="true" />;
}
