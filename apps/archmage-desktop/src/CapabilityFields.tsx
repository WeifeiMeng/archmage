import { useId } from "react";
import { CapabilityIcon, capabilityIconPresets, type CapabilityIconId } from "./CapabilityIcon";
import { isBuiltInCapability, providerLabel, type AgentInstance, type CapabilityKey, type CapabilityWorkspaceAccess } from "./model";

export function CapabilityIconField({ capability, value = "default", disabled, onChange }: {
  capability?: CapabilityKey;
  value?: CapabilityIconId;
  disabled: boolean;
  onChange: (icon: CapabilityIconId) => void;
}) {
  const name = useId();
  const choices = [
    { id: "default" as const, label: capability && isBuiltInCapability(capability) ? "角色默认" : "默认图标" },
    ...Object.entries(capabilityIconPresets).map(([id, preset]) => ({ id: id as CapabilityIconId, label: preset.label })),
  ];
  return <fieldset className="cap-icon-field" disabled={disabled}>
    <legend>能力图标</legend>
    <div className="cap-icon-options">
      {choices.map(({ id, label }) => <label key={id} title={label}>
        <input type="radio" name={name} value={id} checked={value === id} onChange={() => onChange(id)} />
        <CapabilityIcon capability={capability} icon={id} size={19} />
        <span>{label}</span>
      </label>)}
    </div>
  </fieldset>;
}

export function CapabilityAgentOptions({ instances }: { instances: AgentInstance[] }) {
  return instances.map((item) => {
    const provider = providerLabel(item.providerKind);
    return <option key={item.id} value={item.id}>{item.displayName === provider ? provider : `${item.displayName} · ${provider}`}</option>;
  });
}

export function CapabilityWorkspaceField({ value, disabled, onChange }: {
  value: CapabilityWorkspaceAccess;
  disabled: boolean;
  onChange: (access: CapabilityWorkspaceAccess) => void;
}) {
  return <label className="cap-form-field">
    <span>工作区权限</span>
    <select value={value} disabled={disabled}
      onChange={(event) => onChange(event.target.value === "workspace_write" ? "workspace_write" : "read_only")}>
      <option value="read_only">只读</option>
      <option value="workspace_write">可读写</option>
    </select>
  </label>;
}
