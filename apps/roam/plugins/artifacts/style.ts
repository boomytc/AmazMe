// Scoped CSS stylesheet injected for the pi.artifacts side pane and cleanup panel.

export const style = `
[data-pi-artifacts]{--edge:color-mix(in srgb,currentColor 10%,transparent);--mild:color-mix(in srgb,currentColor 5%,transparent);--secondary:var(--semantic-color-text-secondary,GrayText);width:100%;height:100%;min-height:0;min-width:0;display:flex;flex-direction:column;font-size:13px;line-height:1.55;overflow-wrap:anywhere;user-select:text;container-type:inline-size}
[data-pi-artifacts] .ba-top{padding:9px 16px 9px 18px;display:flex;gap:3px;align-items:center;border-bottom:1px solid var(--edge)}
[data-pi-artifacts] .ba-top fieldset{display:flex;gap:2px;margin:0 auto 0 0;padding:0;border:0;min-width:0}
[data-pi-artifacts] :is(:where(.ba-top) button,.ba-icon,.ba-file){font:inherit;color:inherit;border:0;background:none;cursor:pointer;padding:0;border-radius:7px}
[data-pi-artifacts] .ba-top fieldset button{padding:4px 12px;color:var(--secondary)}
[data-pi-artifacts] :is(.ba-top button,.ba-icon):is(:hover,[aria-expanded=true],[aria-pressed=true]){background:var(--mild);color:inherit}
[data-pi-artifacts] .ba-top button[aria-pressed=true]{background:var(--edge);font-weight:500;color:inherit}
[data-pi-artifacts] .ba-icon{width:28px;height:28px;display:grid;place-items:center;color:var(--secondary);flex:none}
[data-pi-artifacts] .ba-icon svg{width:18px;height:18px}
[data-pi-artifacts] button:disabled{cursor:default;opacity:.55}
[data-pi-artifacts]>input{font:inherit;background:var(--mild);color:inherit;padding:6px 10px;margin:10px 14px 0;border:0;border-radius:7px}
[data-pi-artifacts] .ba-list{overflow:auto;flex:auto;min-height:0;padding:6px 8px 20px;overscroll-behavior:contain}
[data-pi-artifacts] :is([data-artifact-thing],.ba-line){position:relative;border-radius:9px}
[data-pi-artifacts] :is([data-artifact-thing],.ba-line):hover{background:var(--mild)}
[data-pi-artifacts] [data-artifact-thing] :is(ul,li){border:0;margin:0;padding:0;background:none;box-shadow:none}
[data-pi-artifacts] [data-artifact-thing] :is(ul,li)::after,[data-pi-artifacts] [data-artifact-thing] :is(ul,li)::before{display:none}
[data-pi-artifacts] [data-things-row],[data-pi-artifacts] .ba-file{display:grid;grid-template-columns:34px minmax(0,1fr);grid-template-rows:20px 18px;align-items:center;column-gap:11px;box-sizing:border-box;padding:10px;min-width:0;height:58px;text-align:left;flex:1;background:none;font-size:14px}
[data-pi-artifacts] [data-things-row]{padding-right:74px;width:100%}
[data-pi-artifacts] [data-things-row]>span:first-child,[data-pi-artifacts] .ba-tile{grid-row:1/3;display:grid;place-items:center;width:34px;height:34px;border-radius:9px;color:light-dark(#6254b5,#b8adff);background:color-mix(in srgb,#8772dd 13%,transparent)}
[data-pi-artifacts] .ba-tile{color:light-dark(#3278ae,#94caf4);background:color-mix(in srgb,#4e9cdf 13%,transparent)}
[data-pi-artifacts] [data-things-row]>span:nth-child(2),[data-pi-artifacts] .ba-name{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:14px;font-weight:500;line-height:20px}
[data-pi-artifacts] :is(.ba-type,.ba-meta){font-size:12px;line-height:18px;color:var(--secondary);overflow:hidden;white-space:nowrap;text-overflow:ellipsis}
[data-pi-artifacts] .ba-type{position:absolute;top:30px;left:55px;right:70px;pointer-events:none}
[data-pi-artifacts] :is(.ba-info,[data-things-row-more]){position:absolute;bottom:auto;margin:0;top:15px;right:8px;width:28px;height:28px;color:var(--secondary)}
[data-pi-artifacts] .ba-info{right:39px}
[data-pi-artifacts] .ba-line{display:flex;align-items:center;gap:3px;padding-right:8px}
[data-pi-artifacts] :is(.ba-instruction,.ba-add){padding:12px;background:var(--mild);border-radius:9px;margin:2px 4px 9px;font-size:13px}
[data-pi-artifacts] .ba-instruction p{user-select:all}
[data-pi-artifacts] .ba-path{font-size:12px;user-select:all}
[data-pi-artifacts] .art-actions{display:flex;align-items:center;flex-wrap:wrap;gap:4px;margin:6px 0}
[data-pi-artifacts] .art-actions :is(input,[data-input]){flex:1 1 140px;min-width:0}
[data-pi-artifacts] summary{font-size:12px;cursor:pointer;margin:6px 0;color:var(--secondary)}
@container(max-width:310px){[data-pi-artifacts] .ba-top fieldset button{padding:4px 6px}}
[data-pi-artifacts] [data-things-row]>span:first-child svg,[data-pi-artifacts] .ba-tile svg{width:20px;height:20px}
[data-pi-artifacts] [data-artifact-thing]:has(.ba-instruction){background:var(--mild)}
[data-pi-artifacts] .ba-list:has([data-artifact-file],[data-artifact-thing]) .ba-empty{display:none}
[data-pi-artifacts] .ba-combined,[data-pi-artifacts] [data-all] .ba-empty{display:none}
[data-pi-artifacts] [data-all]:has(> .ba-empty):has(.pi-artifacts-local > .ba-empty):not(:has([data-artifact-file],[data-artifact-thing])) .ba-combined{display:block}
[data-pi-artifacts] :is(.ba-combined,.ba-empty){padding:12px 10px;color:var(--secondary)}
[data-pi-artifacts] .ba-remove{display:grid;gap:6px;padding-top:8px;border-top:1px solid var(--edge)}
[data-pi-artifacts] :is(.ba-details,.ba-remove){padding:10px;margin:0 8px 6px 10px;border-top:1px solid var(--edge);color:var(--secondary)}
[data-pi-artifacts] .ba-details button{float:right;margin:-5px -10px 0 6px}
[data-pi-artifacts] .ba-remove footer{display:flex;justify-content:flex-end;gap:6px}
[data-pi-artifacts] .ba-remove button{background:var(--mild);border:0;border-radius:6px;padding:5px 10px;font:inherit;color:inherit;cursor:pointer}
[data-pi-artifacts] .ba-remove button:last-child{color:light-dark(#ac3625,#ffa397)}
[data-pi-artifacts] .ba-cleanup{display:grid;gap:12px;padding:10px;min-width:0;grid-template-columns:minmax(0,1fr)}
.ba-cleanup :is(header,footer,fieldset){display:flex;align-items:center;justify-content:space-between;gap:4px;flex-wrap:wrap;margin:0;padding:0;border:0;min-width:0}
.ba-cleanup button{border:none;border-radius:7px;background:var(--mild);padding:6px 9px;font:inherit;color:inherit;cursor:pointer}
.ba-cleanup button:is([aria-pressed=true],:hover){background:var(--edge)}
.ba-cleanup label{display:flex;align-items:center;gap:6px;cursor:pointer}
.ba-cleanup label small{margin-left:auto;flex-shrink:0}
.ba-cleanup small{font-size:12px;color:var(--secondary)}
.ba-cleanup [role=alert]{color:light-dark(#aa382b,#ff9e87)}
.ba-cleanup footer{padding-top:10px;border-top:1px solid var(--edge)}
@container(max-width:275px){[data-pi-artifacts] .ba-top{flex-wrap:wrap}}
.ba-finish{margin-top:16px;border-top:1px solid var(--edge);padding-top:14px}
.ba-finish label{flex-wrap:wrap}.ba-finish input{background:transparent;border:1px solid var(--edge);color:inherit;padding:5px;border-radius:6px;min-width:0;max-width:100%}
.ba-finish footer{margin-top:12px}.ba-finish footer button:last-child{color:light-dark(#ac3625,#ffa397)}
`;
