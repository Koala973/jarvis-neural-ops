import React from "react";

export interface PageHeaderProps {
  code: string;
  title: string;
  description?: string;
  badge?: React.ReactNode;
  actions?: React.ReactNode;
}

export const PageHeader: React.FC<PageHeaderProps> = ({
  code,
  title,
  description,
  badge,
  actions,
}) => {
  return (
    <header className="jv-page-head jv-page-head-unified">
      <div className="jv-page-head-main">
        <div className="jv-page-head-kicker">
          <span className="jv-mono">{code}</span>
          {badge}
        </div>
        <h1 className="jv-page-title">{title}</h1>
        {description && <p className="jv-page-sub">{description}</p>}
      </div>
      {actions && <div className="jv-page-actions">{actions}</div>}
    </header>
  );
};
