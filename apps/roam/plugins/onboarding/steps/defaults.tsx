// New sessions use the model, thinking level and folder chosen here.
import { SessionDefaultsKind } from "@earendil-works/pi-roam/v1/sessions";
import { ErrorLine, RowList, useAction, useMessages, ValueRow } from "@earendil-works/pi-roam/v1/web";
import { ModelPicker } from "@earendil-works/pi-roam/v1/web/providers";
import { LocationPicker } from "@earendil-works/pi-roam/v1/web/sessions";
import { useGlobalStage } from "../global-stage.tsx";
import { messages } from "../messages.ts";
import type { StepProps } from "../step-props.ts";
import { availableDefault, useTourModels } from "../tour-facts.ts";
import styles from "./global-steps.module.css";
import { NotShown, useGlobalThing } from "./global-thing.tsx";
import { AddProvider } from "./provider.tsx";

/** What the rows read of the Session defaults thing: its values. */
const DEFAULTS = ["defaults"] as const;

/** The Session defaults step's control (the coding track's): the model and the folder. */
export function DefaultsStep({ pi }: StepProps) {
	const { t } = useMessages(messages);
	const hold = useGlobalThing(pi, SessionDefaultsKind, DEFAULTS);
	const action = useAction(hold.kind === "ready" ? hold.held : undefined);
	const offered = useTourModels(pi, useGlobalStage().global);
	if (hold.kind !== "ready") return <NotShown hold={hold} />;
	const edit = hold.held.can.edit;
	const { model, location } = hold.held.data.defaults;
	const models = offered.kind === "ready" ? offered.rows : undefined;
	const empty = models?.length === 0;
	// Live picks: one while the last is out goes too, the latest wins.
	const save =
		edit === undefined
			? undefined
			: (fields: Parameters<typeof edit.setFields>[0]) => void action.overlap((ctx) => edit.setFields(fields, ctx));
	return (
		<>
			{empty ? (
				<div className={`${styles.stack} ${styles.connected}`} data-tour-no-chat="">
					<p className={styles.line}>{t("needChatProvider")}</p>
					<AddProvider pi={pi} />
				</div>
			) : null}
			<RowList data={{ "data-tour-rows": "defaults" }}>
				{empty ? null : (
					<ModelPicker
						models={models}
						onChange={save === undefined ? undefined : (chosen) => save({ model: chosen })}
						value={models === undefined ? null : availableDefault(models, model)}
						variant="rows"
					/>
				)}
				<ValueRow
					control={
						<LocationPicker
							look="row"
							onChange={save === undefined ? undefined : (chosen) => save({ location: chosen })}
							takes="choice"
							value={location}
							workspace={pi}
						/>
					}
					label={t("folder")}
				/>
			</RowList>
			<ModelsRefused offered={offered} />
			<ErrorLine text={action.error} />
		</>
	);
}

/** The models' list's refusal or failure, in its words (nothing while it loads or once it is read). */
function ModelsRefused({ offered }: { readonly offered: ReturnType<typeof useTourModels> }) {
	if (offered.kind === "failed") return <ErrorLine text={offered.error} />;
	if (offered.kind === "unavailable") return <ErrorLine text={offered.why} />;
	return null;
}
