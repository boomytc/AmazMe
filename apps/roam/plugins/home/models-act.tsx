// The returning Home's act's rows (`ModelsRows`): the first run's act once a provider reaches new sessions, in the
// place of its Session defaults: Models (each provider with its mark and its models' count; Session defaults' model, opening its rows with a way back; Add provider, a row as the choice's All
// model providers), and Radius's rows under it while the Pi is signed in to Radius. Its rows are Home's value rows, the
// provider choice's rows (value-rows.module.css).

import type { WorkspaceId } from "@earendil-works/pi-roam/v1";
import {
	type BuiltInModelProvider,
	builtInModelProviders,
	CompatibleKind,
	ModelProvider,
	type ProviderRows,
} from "@earendil-works/pi-roam/v1/providers";
import { RadiusModels } from "@earendil-works/pi-roam/v1/radius";
import {
	AddThing,
	ChevronRightIcon,
	KeyIcon,
	SettingsIcon,
	useHeld,
	useMessages,
} from "@earendil-works/pi-roam/v1/web";
import {
	firstOffered,
	type SessionModelsHold,
	shownChoice,
	useSessionModels,
} from "@earendil-works/pi-roam/v1/web/providers";
import { useId, useState } from "react";
import { useChosenModel, useMakesProviders } from "./defaults-act.tsx";
import type { GlobalThing } from "./global-things.ts";
import { messages } from "./messages.ts";
import { Mark } from "./provider-mark.tsx";
import rows from "./value-rows.module.css";

/**
 * Models' rows (see the file's head): each provider with its mark and its models' count; Session defaults' model, opening
 * its rows; then Add provider.
 */
export function ModelsRows({
	pi,
	providers,
	defaults,
	onDefaults,
}: {
	readonly pi: WorkspaceId;
	readonly providers: readonly GlobalThing[];
	readonly defaults: GlobalThing | undefined;
	readonly onDefaults: () => void;
}) {
	const { t } = useMessages(messages);
	const offered = useSessionModels(pi, "new");
	const models = offered.kind === "ready" ? offered.rows : undefined;
	const summaryId = useId();
	const choice = useDefaultsModel(pi, defaults, models);
	const maker = useMakesProviders(pi);
	const [adding, setAdding] = useState(false);

	return (
		<>
			<div className={rows.rows}>
				<ProviderList pi={pi} providers={providers} />
				<button
					aria-describedby={choice === undefined ? undefined : summaryId}
					aria-label={t("sessionDefaults")}
					className={rows.row}
					data-home-defaults-row=""
					onClick={onDefaults}
					type="button"
				>
					<span aria-hidden="true" className={rows.mark}>
						<SettingsIcon />
					</span>
					<span className={rows.key}>
						{t("sessionDefaults")}
						{choice === undefined ? null : (
							<span className={rows.detail} id={summaryId}>
								{choice.name} ·&nbsp;{choice.thinking}
							</span>
						)}
					</span>
					<ChevronRightIcon />
				</button>
				{maker ? (
					<button className={rows.row} data-home-add-provider="" onClick={() => setAdding(true)} type="button">
						<span aria-hidden="true" className={rows.mark}>
							<KeyIcon />
						</span>
						<span className={`${rows.key} ${rows.link}`}>{t("addProvider")}</span>
						<ChevronRightIcon />
					</button>
				) : null}
			</div>
			{adding ? (
				<AddThing
					kind={ModelProvider}
					onAdded={() => setAdding(false)}
					onClose={() => setAdding(false)}
					workspace={pi}
				/>
			) : null}
		</>
	);
}

/**
 * A row for each of Global's model providers: its mark, its name and how many models it offers (in a value-rows list;
 * also the first run's Connected act's).
 */
export function ProviderList({
	pi,
	providers,
}: {
	readonly pi: WorkspaceId;
	readonly providers: readonly GlobalThing[];
}) {
	const offered = useSessionModels(pi, "new");
	return providers.map((provider) => (
		<div className={rows.row} data-home-provider={provider.thing} key={provider.thing}>
			<span aria-hidden="true" className={rows.mark}>
				<Mark kind={provider.kind} name={provider.name} />
			</span>
			<span className={rows.key}>
				{provider.name}
				<span className={rows.detail}>
					<ProviderSummary offered={offered} pi={pi} provider={provider} />
				</span>
			</span>
		</div>
	));
}

export type ProviderSummaryProps = {
	readonly offered: SessionModelsHold;
	readonly pi: WorkspaceId;
	readonly provider: GlobalThing;
};

/** The same live counts and loading states in Home and the tour. */
export function ProviderSummary({ pi, provider, offered }: ProviderSummaryProps) {
	const { t } = useMessages(messages);
	const models = offered.kind === "ready" ? offered.rows : undefined;
	if (offered.kind === "loading") return t("loadingModels");
	const count = models?.find((row) => row.provider === provider.thing)?.models.length;
	if (count === undefined) return t("modelsUnavailable");
	const Kind =
		provider.kind === RadiusModels.name
			? RadiusModels
			: provider.kind === CompatibleKind.name
				? CompatibleKind
				: builtInModelProviders().find((kind) => kind.name === provider.kind);
	if (Kind === undefined) return count === 0 ? t("noModels") : t("modelsCount", count);
	return <ModelCounts Kind={Kind} pi={pi} provider={provider} chat={count} />;
}

const TYPED = ["typedModels"] as const;

/** Home also counts tool models, while Session defaults and the picker keep their chat-only rows. */
function ModelCounts({
	Kind,
	pi,
	provider,
	chat,
}: {
	readonly Kind: BuiltInModelProvider | typeof CompatibleKind | typeof RadiusModels;
	readonly pi: WorkspaceId;
	readonly provider: GlobalThing;
	readonly chat: number;
}) {
	const { t } = useMessages(messages);
	const hold = useHeld(Kind.contract, { workspace: pi, thing: provider.thing }, TYPED);
	if (hold.kind === "loading") return t("loadingModels");
	if (hold.kind !== "ready") return chat > 0 ? t("chatModelsCount", chat) : t("modelsUnavailable");
	const { typedModels } = hold.held.data;
	const images = typedModels.filter((model) => model.type === "image").length;
	const decisions = typedModels.filter((model) => model.type === "classifier").length;
	const counts = [];
	if (chat) counts.push(t("chatModelsCount", chat));
	if (images) counts.push(t("imageModelsCount", images));
	if (decisions) counts.push(t("decisionModelsCount", decisions));
	return counts.length ? counts.join(" · ") : t("noModels");
}

/**
 * The model Session defaults give a new session (the first offered while none is chosen), with its name and the
 * thinking level it runs at.
 */
function useDefaultsModel(
	pi: WorkspaceId,
	defaults: GlobalThing | undefined,
	models: readonly ProviderRows[] | undefined,
): { readonly name: string; readonly thinking: string } | undefined {
	const chosen = useChosenModel(pi, defaults);
	const value = chosen === undefined ? undefined : (chosen ?? firstOffered(models));
	return value === undefined || value === null ? undefined : shownChoice(models, value);
}
