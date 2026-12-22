import { autoUpdate, computePosition, flip, offset, shift, size } from "@floating-ui/dom";
import type { KeyboardEvent as ReactKeyboardEvent, RefObject } from "react";
import { useEffect, useId, useLayoutEffect, useMemo, useReducer, useRef } from "react";
import { createPortal } from "react-dom";
import type { Locale } from "../locale.ts";
import type { PanelField } from "../panels.ts";
import { translate } from "../strings.ts";
import { Icon } from "./primitives.tsx";

type ComboboxFieldProps = Pick<
	Extract<PanelField, { kind: "combobox" }>,
	"id" | "label" | "value" | "options" | "placeholder"
> & {
	readonly locale: Locale;
	readonly disabled: boolean;
	readonly describedBy?: string;
	readonly popupContainer: RefObject<HTMLElement | null>;
	readonly onChange: (value: string) => void;
};

type Option = ComboboxFieldProps["options"][number];

const searchText = (value: string): string =>
	value
		.normalize("NFKC")
		.toLocaleLowerCase()
		.replace(/[\s._-]+/gu, "");

export interface ComboboxState {
	readonly open: boolean;
	readonly query: string | null;
	readonly highlightedIndex: number;
	readonly suppressNextFocusOpen: boolean;
}

export const INITIAL_COMBOBOX_STATE: ComboboxState = {
	open: false,
	query: null,
	highlightedIndex: 0,
	suppressNextFocusOpen: false,
};

export type ComboboxAction =
	| { readonly type: "focus"; readonly disabled: boolean; readonly selectedIndex: number }
	| { readonly type: "open"; readonly disabled: boolean; readonly index: number }
	| { readonly type: "query"; readonly value: string }
	| { readonly type: "highlight"; readonly index: number }
	| { readonly type: "select"; readonly suppressFocusOpen: boolean }
	| { readonly type: "close" }
	| { readonly type: "clearSuppressFocus" };

export function reduceComboboxState(state: ComboboxState, action: ComboboxAction): ComboboxState {
	switch (action.type) {
		case "focus":
			if (state.suppressNextFocusOpen) {
				return { ...state, suppressNextFocusOpen: false };
			}
			if (action.disabled || state.open) return state;
			return {
				...state,
				open: true,
				highlightedIndex: action.selectedIndex >= 0 ? action.selectedIndex : 0,
			};
		case "open":
			if (action.disabled) return state;
			return {
				...state,
				open: true,
				highlightedIndex: action.index,
				suppressNextFocusOpen: false,
			};
		case "query":
			return {
				...state,
				open: true,
				query: action.value,
				highlightedIndex: 0,
				suppressNextFocusOpen: false,
			};
		case "highlight":
			return state.highlightedIndex === action.index
				? state
				: { ...state, highlightedIndex: action.index };
		case "select":
			return {
				open: false,
				query: null,
				highlightedIndex: 0,
				suppressNextFocusOpen: action.suppressFocusOpen,
			};
		case "close":
			if (!state.open && state.query === null) return state;
			return {
				...state,
				open: false,
				query: null,
			};
		case "clearSuppressFocus":
			return state.suppressNextFocusOpen ? { ...state, suppressNextFocusOpen: false } : state;
	}
}

export function shouldIgnoreComboboxKey(event: {
	readonly key: string;
	readonly isComposing?: boolean;
}): boolean {
	return event.isComposing === true || event.key === "Process";
}

export function comboboxDisplayValue(
	options: readonly Option[],
	selectedValue: string,
	query: string | null,
): string {
	if (query !== null) return query;
	return options.find((option) => option.value === selectedValue)?.label ?? "";
}

export function ComboboxField({
	id,
	label,
	value,
	options,
	placeholder,
	locale,
	disabled,
	describedBy,
	popupContainer,
	onChange,
}: ComboboxFieldProps) {
	const listboxId = useId();
	const groupRef = useRef<HTMLDivElement>(null);
	const inputRef = useRef<HTMLInputElement>(null);
	const popupRef = useRef<HTMLDivElement>(null);
	const listRef = useRef<HTMLDivElement>(null);

	const [state, dispatch] = useReducer(reduceComboboxState, INITIAL_COMBOBOX_STATE);
	const { open, query, highlightedIndex } = state;
	const isOpen = open && !disabled;

	useEffect(() => {
		if (disabled && open) {
			dispatch({ type: "close" });
		}
	}, [disabled, open]);

	const selected = useMemo(
		() => options.find((option) => option.value === value) ?? null,
		[options, value],
	);
	const inputValue = comboboxDisplayValue(options, value, query);
	const filtered = useMemo(() => {
		if (query === null || query.trim().length === 0) return options;
		const needle = searchText(query);
		return options.filter((option) =>
			searchText(`${option.label} ${option.value}`).includes(needle),
		);
	}, [options, query]);

	const activeIndex =
		filtered.length === 0
			? -1
			: Math.min(Math.max(highlightedIndex, 0), filtered.length - 1);

	const selectedFilteredIndex =
		selected === null
			? -1
			: filtered.findIndex((option) => option.value === selected.value);

	const close = (): void => {
		dispatch({ type: "close" });
	};

	const openWithSelection = (preferredIndex?: number): void => {
		dispatch({
			type: "open",
			disabled,
			index: preferredIndex ?? (selectedFilteredIndex >= 0 ? selectedFilteredIndex : 0),
		});
	};

	const selectOption = (option: Option): void => {
		const input = inputRef.current;
		const willFocus = input !== null && document.activeElement !== input;
		dispatch({ type: "select", suppressFocusOpen: willFocus });
		onChange(option.value);
		if (willFocus) {
			input.focus({ preventScroll: true });
			dispatch({ type: "clearSuppressFocus" });
		}
	};

	useLayoutEffect(() => {
		const anchor = groupRef.current;
		const node = popupRef.current;
		if (!isOpen || !anchor || !node) return;
		const viewport = { boundary: [], padding: 8 };
		let revision = 0;
		const stop = autoUpdate(anchor, node, () => {
			const current = ++revision;
			void computePosition(anchor, node, {
				strategy: "fixed",
				placement: "bottom-start",
				middleware: [
					offset(6),
					flip(viewport),
					shift(viewport),
					size({
						...viewport,
						apply({ rects, availableWidth, availableHeight }) {
							if (current !== revision) return;
							node.style.setProperty("--anchor-width", `${rects.reference.width}px`);
							node.style.setProperty("--available-width", `${Math.max(0, availableWidth)}px`);
							node.style.setProperty("--available-height", `${Math.max(0, availableHeight)}px`);
						},
					}),
				],
			}).then(({ x, y }) => {
				if (current !== revision) return;
				node.style.left = `${x}px`;
				node.style.top = `${y}px`;
			});
		});
		return () => {
			revision++;
			stop();
		};
	}, [isOpen, filtered.length]);

	useEffect(() => {
		if (!isOpen) return;
		const onPointerDown = (event: MouseEvent): void => {
			const target = event.target;
			if (!(target instanceof Node)) return;
			if (groupRef.current?.contains(target) || popupRef.current?.contains(target))
				return;
			dispatch({ type: "close" });
		};
		document.addEventListener("mousedown", onPointerDown, true);
		return () => document.removeEventListener("mousedown", onPointerDown, true);
	}, [isOpen]);

	useEffect(() => {
		if (!isOpen || activeIndex < 0) return;
		const optionNode = listRef.current?.querySelector<HTMLElement>(
			`[data-index="${activeIndex}"]`,
		);
		optionNode?.scrollIntoView({ block: "nearest" });
	}, [isOpen, activeIndex]);

	const handleKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>): void => {
		if (
			disabled ||
			shouldIgnoreComboboxKey({ key: event.key, isComposing: event.nativeEvent.isComposing })
		)
			return;
		if (event.key === "ArrowDown") {
			event.preventDefault();
			if (!open) {
				openWithSelection();
			} else if (filtered.length > 0) {
				dispatch({ type: "highlight", index: (activeIndex + 1) % filtered.length });
			}
			return;
		}
		if (event.key === "ArrowUp") {
			event.preventDefault();
			if (!open) {
				openWithSelection(Math.max(0, filtered.length - 1));
			} else if (filtered.length > 0) {
				dispatch({
					type: "highlight",
					index: (activeIndex - 1 + filtered.length) % filtered.length,
				});
			}
			return;
		}
		if (event.key === "Home" && open && filtered.length > 0) {
			event.preventDefault();
			dispatch({ type: "highlight", index: 0 });
			return;
		}
		if (event.key === "End" && open && filtered.length > 0) {
			event.preventDefault();
			dispatch({ type: "highlight", index: filtered.length - 1 });
			return;
		}
		if (event.key === "Enter" && open) {
			event.preventDefault();
			const option = activeIndex >= 0 ? filtered[activeIndex] : undefined;
			if (option !== undefined) selectOption(option);
			return;
		}
		if (event.key === "Escape" && open) {
			event.preventDefault();
			event.stopPropagation();
			close();
			return;
		}
		if (event.key === "Tab" && open) {
			close();
		}
	};

	const activeOptionId =
		isOpen && activeIndex >= 0 ? `${listboxId}-opt-${activeIndex}` : undefined;
	const portalTarget = popupContainer.current ?? document.body;

	return (
		<>
			<div ref={groupRef} className="combobox-input">
				<input
					ref={inputRef}
					id={id}
					type="text"
					role="combobox"
					className="modal-input"
					value={inputValue}
					disabled={disabled}
					placeholder={placeholder}
					aria-label={label}
					aria-describedby={describedBy}
					aria-autocomplete="list"
					aria-expanded={isOpen}
					aria-controls={isOpen ? listboxId : undefined}
					aria-activedescendant={activeOptionId}
					autoComplete="off"
					spellCheck={false}
					onFocus={() => {
						dispatch({
							type: "focus",
							disabled,
							selectedIndex: selectedFilteredIndex,
						});
					}}
					onChange={(event) => {
						dispatch({ type: "query", value: event.currentTarget.value });
					}}
					onKeyDown={handleKeyDown}
					onBlur={(event) => {
						const related = event.relatedTarget;
						if (
							related instanceof Node &&
							(groupRef.current?.contains(related) ||
								popupRef.current?.contains(related))
						)
							return;
						close();
					}}
				/>
				<button
					type="button"
					tabIndex={-1}
					className="combobox-toggle"
					disabled={disabled}
					aria-label={label}
					aria-expanded={isOpen}
					onMouseDown={(event) => event.preventDefault()}
					onClick={() => {
						if (isOpen) {
							close();
						} else {
							openWithSelection();
							inputRef.current?.focus({ preventScroll: true });
						}
					}}
				>
					<Icon name="chevron-down" />
				</button>
			</div>
			{isOpen
				? createPortal(
						<div
							ref={popupRef}
							className="combobox-positioner"
							style={{ position: "fixed" }}
						>
							<div className="combobox-dropdown">
								{filtered.length === 0 ? (
									<div className="menu-empty" role="status">
										{translate(locale, "modal.noMatches")}
									</div>
								) : null}
								<div
									ref={listRef}
									id={listboxId}
									role="listbox"
									className="combobox-list"
									aria-label={label}
								>
									{filtered.map((option, index) => {
										const isSelected = option.value === value;
										const isHighlighted = index === activeIndex;
										return (
											<div
												key={option.value}
												id={`${listboxId}-opt-${index}`}
												role="option"
												data-index={index}
												aria-selected={isSelected}
												data-selected={isSelected ? "" : undefined}
												data-highlighted={isHighlighted ? "" : undefined}
												className="combobox-option"
												onMouseDown={(event) => event.preventDefault()}
												onMouseMove={() => {
													if (highlightedIndex !== index)
														dispatch({ type: "highlight", index });
												}}
												onClick={() => selectOption(option)}
											>
												{isSelected ? (
													<span className="combobox-indicator" aria-hidden="true">
														<Icon name="check" />
													</span>
												) : null}
												<span>{option.label}</span>
												{option.value !== option.label ? (
													<small>{option.value}</small>
												) : null}
											</div>
										);
									})}
								</div>
							</div>
						</div>,
						portalTarget,
					)
				: null}
		</>
	);
}
