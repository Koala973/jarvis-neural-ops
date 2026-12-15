import React from "react";

export interface SwitchProps {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  ariaLabel: string;
  size?: "sm" | "md";
  id?: string;
}

export const Switch: React.FC<SwitchProps> = ({
  checked,
  onChange,
  disabled = false,
  ariaLabel,
  size = "md",
  id,
}) => {
  return (
    <button
      id={id}
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      className={size === "sm" ? "jv-switch jv-switch-sm" : "jv-switch"}
      onClick={() => onChange(!checked)}
    >
      <span className="jv-switch-thumb" aria-hidden="true" />
    </button>
  );
};
