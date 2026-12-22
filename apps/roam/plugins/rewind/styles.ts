// Scoped CSS stylesheet injected for pi.rewind turn controls, footer buttons, dialogs, and toasts.

export const REWIND_CSS = `
[data-transcript-user="own"]{position:relative}
.pi-rewind-user-controls{display:flex;align-items:center;justify-content:flex-end;gap:6px;grid-column:1/-1;justify-self:end;flex:none;margin-top:3px;min-height:24px;font-size:12px}
.pi-rewind-hover-actions{display:inline-flex;align-items:center;gap:2px;opacity:.55;transition:opacity 120ms ease}
[data-transcript-user="own"]:hover .pi-rewind-hover-actions,[data-transcript-user="own"]:focus-within .pi-rewind-hover-actions,.pi-rewind-hover-actions:focus-within{opacity:1}
.pi-rewind-icon-btn{display:inline-flex;align-items:center;gap:4px;height:24px;padding:0 7px;border:none;border-radius:6px;background:transparent;color:var(--semantic-color-text-secondary,#8b929e);font:inherit;font-size:12px;line-height:1;cursor:pointer;white-space:nowrap}
.pi-rewind-icon-btn:hover{background:color-mix(in srgb,currentColor 12%,transparent);color:var(--semantic-color-text-primary,inherit)}
.pi-rewind-icon-btn:disabled{opacity:.45;cursor:not-allowed}

.pi-rewind-footer-cluster{display:inline-flex;align-items:center;gap:4px;margin-inline-start:6px}
.pi-rewind-footer-btn{display:inline-flex;align-items:center;gap:4px;height:24px;padding:0 8px;border:1px solid color-mix(in srgb,currentColor 16%,transparent);border-radius:999px;background:transparent;color:var(--semantic-color-text-secondary,#8b929e);font:inherit;font-size:11.5px;cursor:pointer;white-space:nowrap}
.pi-rewind-footer-btn:hover{background:color-mix(in srgb,currentColor 10%,transparent);color:var(--semantic-color-text-primary,inherit)}
.pi-rewind-footer-btn[data-warn]{border-color:rgba(217,149,33,.45);color:#e5a93b}

.pi-rewind-backdrop{position:fixed;inset:0;z-index:2000;display:flex;align-items:center;justify-content:center;padding:16px;background:rgba(0,0,0,.52);backdrop-filter:blur(2px)}
.pi-rewind-dialog{width:min(560px,100%);max-height:min(82vh,680px);display:flex;flex-direction:column;border-radius:14px;border:1px solid var(--semantic-color-border-secondary,rgba(128,128,128,.25));background:var(--semantic-color-background-surface,Canvas);color:var(--semantic-color-text-primary,CanvasText);box-shadow:0 20px 60px rgba(0,0,0,.45);overflow:hidden;font-family:inherit}
.pi-rewind-header{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:14px 18px 12px;border-bottom:1px solid color-mix(in srgb,currentColor 10%,transparent)}
.pi-rewind-title{margin:0;font-size:15px;font-weight:600}
.pi-rewind-close{width:28px;height:28px;border:none;border-radius:7px;background:transparent;color:var(--semantic-color-text-secondary,#8b929e);font-size:18px;cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.pi-rewind-close:hover{background:color-mix(in srgb,currentColor 10%,transparent);color:inherit}
.pi-rewind-body{padding:14px 18px;overflow:auto;display:flex;flex-direction:column;gap:12px}
.pi-rewind-footer{display:flex;align-items:center;justify-content:flex-end;gap:8px;padding:12px 18px;border-top:1px solid color-mix(in srgb,currentColor 10%,transparent)}
.pi-rewind-btn{height:32px;padding:0 14px;border-radius:8px;border:1px solid color-mix(in srgb,currentColor 18%,transparent);background:transparent;color:inherit;font:inherit;font-size:13px;cursor:pointer}
.pi-rewind-btn:hover:not(:disabled){background:color-mix(in srgb,currentColor 8%,transparent)}
.pi-rewind-btn[data-primary]{background:#2563eb;border-color:transparent;color:#fff;font-weight:500}
.pi-rewind-btn[data-primary]:hover:not(:disabled){filter:brightness(1.08)}
.pi-rewind-btn[data-danger]{background:#c94a4a;border-color:transparent;color:#fff;font-weight:500}
.pi-rewind-btn:disabled{opacity:.5;cursor:not-allowed}

.pi-rewind-quote{padding:9px 12px;border-radius:8px;background:color-mix(in srgb,currentColor 6%,transparent);font-size:13px;line-height:1.45;white-space:pre-wrap;word-break:break-word;max-height:110px;overflow:auto}
.pi-rewind-note{font-size:12px;color:var(--semantic-color-text-secondary,#8b929e);line-height:1.45}
.pi-rewind-warn{padding:8px 10px;border-radius:8px;background:rgba(217,149,33,.12);border:1px solid rgba(217,149,33,.32);font-size:12px;line-height:1.45;color:#e8b654}
.pi-rewind-err{padding:8px 10px;border-radius:8px;background:rgba(220,76,76,.14);border:1px solid rgba(220,76,76,.35);font-size:12px;color:#f28b82}
.pi-rewind-check{display:flex;align-items:center;gap:8px;font-size:13px;cursor:pointer;user-select:none}
.pi-rewind-textarea{width:100%;min-height:110px;max-height:300px;padding:10px 12px;border-radius:9px;border:1px solid color-mix(in srgb,currentColor 18%,transparent);background:color-mix(in srgb,currentColor 4%,transparent);color:inherit;font:inherit;font-size:13.5px;line-height:1.5;resize:vertical;box-sizing:border-box}
.pi-rewind-textarea:focus{outline:2px solid var(--semantic-color-border-focus,#3b82f6);outline-offset:-1px}

.pi-rewind-radio-group{display:flex;flex-direction:column;gap:8px}
.pi-rewind-radio-card{display:flex;align-items:flex-start;gap:10px;padding:10px 12px;border-radius:10px;border:1px solid color-mix(in srgb,currentColor 14%,transparent);cursor:pointer;transition:border-color 120ms ease,background 120ms ease}
.pi-rewind-radio-card[data-selected]{border-color:var(--semantic-color-border-focus,#3b82f6);background:color-mix(in srgb,#3b82f6 8%,transparent)}
.pi-rewind-radio-card input{margin-top:3px}
.pi-rewind-radio-title{font-size:13px;font-weight:500}
.pi-rewind-radio-desc{font-size:12px;color:var(--semantic-color-text-secondary,#8b929e);margin-top:2px;line-height:1.4}

.pi-rewind-diff-list{margin-top:8px;padding:8px 10px;border-radius:8px;background:color-mix(in srgb,currentColor 5%,transparent);max-height:160px;overflow:auto;display:flex;flex-direction:column;gap:4px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:11.5px}
.pi-rewind-diff-row{display:flex;align-items:center;justify-content:space-between;gap:8px}
.pi-rewind-diff-path{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pi-rewind-diff-stat{flex:none;display:inline-flex;gap:6px}
.pi-rewind-stat-add{color:#4ade80}
.pi-rewind-stat-del{color:#f87171}
.pi-rewind-stat-mod{color:#fbbf24}

.pi-rewind-tabs{display:flex;gap:6px;padding:10px 18px 0;border-bottom:1px solid color-mix(in srgb,currentColor 10%,transparent)}
.pi-rewind-tab{padding:6px 12px 9px;border:none;border-bottom:2px solid transparent;background:transparent;color:var(--semantic-color-text-secondary,#8b929e);font:inherit;font-size:13px;font-weight:500;cursor:pointer}
.pi-rewind-tab[data-active]{color:inherit;border-bottom-color:var(--semantic-color-border-focus,#3b82f6)}
.pi-rewind-list{display:flex;flex-direction:column;gap:6px}
.pi-rewind-list-item{display:flex;align-items:flex-start;justify-content:space-between;gap:10px;padding:10px 12px;border-radius:10px;border:1px solid color-mix(in srgb,currentColor 11%,transparent);background:color-mix(in srgb,currentColor 3%,transparent)}
.pi-rewind-list-item[data-current]{border-color:var(--semantic-color-border-focus,#3b82f6);background:color-mix(in srgb,#3b82f6 8%,transparent)}
.pi-rewind-list-main{min-width:0;flex:1}
.pi-rewind-list-title{font-size:13px;font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pi-rewind-list-sub{font-size:12px;color:var(--semantic-color-text-secondary,#8b929e);margin-top:3px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pi-rewind-list-actions{display:flex;align-items:center;gap:4px;flex:none}
.pi-rewind-badge{display:inline-flex;align-items:center;padding:1px 6px;border-radius:999px;font-size:10.5px;background:color-mix(in srgb,currentColor 10%,transparent);color:var(--semantic-color-text-secondary,#8b929e);margin-inline-start:6px}
.pi-rewind-badge[data-git]{background:rgba(74,222,128,.14);color:#4ade80}

.pi-rewind-toast{position:fixed;bottom:24px;right:24px;z-index:2100;display:flex;align-items:center;gap:10px;padding:10px 14px;border-radius:10px;border:1px solid var(--semantic-color-border-secondary,rgba(128,128,128,.28));background:var(--semantic-color-background-surface,Canvas);color:var(--semantic-color-text-primary,CanvasText);box-shadow:0 10px 30px rgba(0,0,0,.38);font-size:13px}
.pi-rewind-toast[data-error]{border-color:rgba(220,76,76,.5);color:#f28b82}
@media (hover:none){.pi-rewind-hover-actions{opacity:1}}
.pi-rewind-dialog,.pi-rewind-toast{--semantic-color-text-secondary:color-mix(in srgb,var(--semantic-color-text-primary,CanvasText) 77%,var(--semantic-color-background-surface,Canvas))}
`;
