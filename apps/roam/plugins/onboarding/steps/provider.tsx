// The provider step's control. While no provider is placed in the box: Home's provider choice (our look for the
// reference's Claude / ChatGPT / Copilot / Other…), each signing in in place and making the provider in Global as the
// reference's choices did. Once one is signed in, its card's mark flies into the box's slot as on Home (`GlobalStage`;
// a phone, reduced motion or a sign-in with no card make it appear in place), the choice staying until it landed; then
// this step places it (`stage.arrive`), at once when one was there on arrival. Placed: show each provider's model counts.
// Disconnecting the last provider starts the step over.

import { Button } from "@earendil-works/elanor-react";
import { ThingKindsView, type WorkspaceId } from "@earendil-works/pi-roam/v1";
import { ModelProvider } from "@earendil-works/pi-roam/v1/providers";
import {
	AddThing,
	ErrorLine,
	NotAvailable,
	RowList,
	useComponent,
	useHeld,
	useMessages,
	useNarrowViewport,
	useWatch,
	useWorkspace,
	ValueRow,
} from "@earendil-works/pi-roam/v1/web";
import {
	type GlobalThing,
	MarkFlight,
	ProviderChoice,
	type ProviderChoiceProps,
	ProviderSummary,
	type SignedIn,
} from "@earendil-works/pi-roam/v1/web/home";
import { ProviderMark, useSessionModels } from "@earendil-works/pi-roam/v1/web/providers";
import { useCallback, useEffect, useState } from "react";
import { type Flight, type Landing, NO_LANDING, type Stage, useGlobalStage } from "../global-stage.tsx";
import { messages } from "../messages.ts";
import { fadeMs, reducedMotion } from "../motion.ts";
import type { StepProps } from "../step-props.ts";
import { BOX_SQUARE } from "../strip.tsx";
import styles from "./global-steps.module.css";

/** The provider step's control (see the file's head): Global's things' hold, then the choice or who is connected. */
export function ProviderStep(props: StepProps) {
	const things = useGlobalStage().global;
	switch (things.kind) {
		case "loading":
			return null;
		case "unavailable":
			return <NotAvailable />;
		case "failed":
			return <ErrorLine text={things.error} />;
		case "ready":
			return <Provider {...props} providers={things.providers} radius={things.radius} />;
	}
}

/** What the step draws once Global's things are read: its props, the providers and the Radius thing. */
type ProviderProps = StepProps & {
	readonly providers: readonly GlobalThing[];
	readonly radius: ProviderChoiceProps["radius"];
};

/**
 * The choice until a provider is placed in the box (at once when one was there on arrival), then the connected
 * providers.
 */
function Provider({ pi, state, placed, providers, radius }: ProviderProps) {
	const stage = useGlobalStage();
	const [arrivedWith, setArrivedWith] = useState(providers.length > 0);
	useLanding(stage, providers[0]);
	usePlacing(stage, providers[0], placed, arrivedWith);
	const { setLanding, unarrive } = stage;
	// Leaving the step ends what it had under way: the box shows the providers as they are.
	useEffect(() => () => setLanding(NO_LANDING), [setLanding]);
	// The last provider disconnected (here or anywhere else): the step starts over at the choice.
	const gone = providers.length === 0 && (placed || arrivedWith);
	useEffect(() => {
		if (!gone) return;
		setArrivedWith(false);
		setLanding(NO_LANDING);
		unarrive("provider");
	}, [gone, setLanding, unarrive]);
	if (state.kind === "loading") return null;
	if (providers.length > 0 && (placed || arrivedWith)) return <Connected pi={pi} providers={providers} />;
	return (
		<div className={styles.stack} data-tour-providers="">
			{stage.landing.kind === "flying" && stage.landing.flight !== null && providers[0] !== undefined ? (
				<MarkLanding flight={stage.landing.flight} provider={providers[0]} setLanding={setLanding} />
			) : null}
			<ProviderChoice
				models={undefined}
				onSignedIn={(signedIn: SignedIn) => setLanding((was) => (was.kind === "none" ? signedOf(signedIn) : was))}
				pi={pi}
				radius={radius}
			/>
		</div>
	);
}

/** A sign-in finished, its card's mark the flight's source. */
function signedOf({ source }: SignedIn): Landing {
	return { kind: "signed", source };
}

/**
 * Once a sign-in finished and its provider is listed (`first`: the step's choice shows only while none is), it lands:
 * its mark flies into the slot (`MarkLanding`: Home's flight, after the beat for the card's "Signed in" to be read,
 * the slot turning to take it about half way), or after a fade appears in place on a phone, with reduced motion and
 * for a sign-in with no card. Each change is made only while the landing is still this one's: leaving the step ends it.
 */
function useLanding(stage: Stage, first: GlobalThing | undefined): void {
	const narrow = useNarrowViewport();
	const { landing, setLanding, slot } = stage;
	useEffect(() => {
		if (landing.kind !== "signed" || first === undefined) return;
		const source = landing.source !== null && !narrow && !reducedMotion() ? landing.source : null;
		const target = slot.current;
		if (source !== null && target !== null) {
			setLanding({ kind: "flying", receiving: false, flight: { source, slot: target } });
			return;
		}
		setLanding(APPEARING);
		void appear(first, setLanding);
	}, [landing, first, narrow, slot, setLanding]);
}

const APPEARING: Landing = { kind: "flying", receiving: false, flight: null };

/**
 * Places the provider step's thing (`stage.arrive`): at once when a provider was there on arrival, else once the one
 * connected here landed. One listed without a sign-in of the choice's (All model providers' sheet, another page) gets a
 * moment's grace for the choice's own sign-in to hand its card's mark first (Home's), then appears in place.
 */
function usePlacing(stage: Stage, first: GlobalThing | undefined, placed: boolean, arrivedWith: boolean): void {
	const { landing, setLanding, arrive } = stage;
	useEffect(() => {
		if (placed || first === undefined || landing.kind === "signed" || landing.kind === "flying") return;
		if (arrivedWith || landing.kind === "landed") {
			arrive("provider");
			return;
		}
		const timer = setTimeout(() => setLanding({ kind: "landed", thing: first.thing, arrival: "appear" }), GRACE);
		return () => clearTimeout(timer);
	}, [placed, first, landing, arrivedWith, arrive, setLanding]);
}

/** How long a provider listed without the choice's sign-in waits for one (Home's first run's grace). */
const GRACE = 1500;

/** `provider` appearing in place (see `useLanding`): after Elanor's fade. */
async function appear(provider: GlobalThing, setLanding: Stage["setLanding"]): Promise<void> {
	await new Promise((resolve) => setTimeout(resolve, fadeMs()));
	setLanding((was) =>
		was.kind === "flying" && was.flight === null ? { kind: "landed", thing: provider.thing, arrival: "appear" } : was,
	);
}

/**
 * A flight under way (Home's `MarkFlight`): the slot turns to take the mark when the flight says, the provider lands
 * once it is in; without Home's flight it appears in place. Each change is made only while the landing is still this
 * one's.
 */
function MarkLanding({
	provider,
	flight,
	setLanding,
}: {
	readonly provider: GlobalThing;
	readonly flight: Flight;
	readonly setLanding: Stage["setLanding"];
}) {
	const Fly = useComponent(MarkFlight);
	const still = useCallback(
		(next: (was: Extract<Landing, { kind: "flying" }>) => Landing) =>
			setLanding((was) => (was.kind === "flying" && was.flight === flight ? next(was) : was)),
		[setLanding, flight],
	);
	useEffect(() => {
		if (Fly === undefined) still(() => ({ kind: "landed", thing: provider.thing, arrival: "appear" }));
	}, [Fly, still, provider.thing]);
	if (Fly === undefined) return null;
	return (
		<Fly
			kind={provider.kind}
			onLanded={() => still(() => ({ kind: "landed", thing: provider.thing, arrival: "flight" }))}
			onReceiving={() => still((was) => ({ ...was, receiving: true }))}
			size={BOX_SQUARE}
			slot={flight.slot}
			source={flight.source}
		/>
	);
}

function Connected({ pi, providers }: { readonly pi: WorkspaceId; readonly providers: readonly GlobalThing[] }) {
	const offered = useSessionModels(pi, "new");
	return (
		<div className={`${styles.stack} ${styles.connected}`} data-tour-connected="">
			<RowList data={{ "data-tour-provider-rows": "" }}>
				{providers.map((provider) => (
					<ValueRow
						control={
							<span className={styles.count}>
								<ProviderSummary offered={offered} pi={pi} provider={provider} />
							</span>
						}
						data={{ "data-tour-provider": provider.thing }}
						key={provider.thing}
						label={
							<span className={styles.provider}>
								<ProviderMark kind={provider.kind} name={provider.name} />
								{provider.name}
							</span>
						}
					/>
				))}
			</RowList>
			<AddProvider pi={pi} />
		</div>
	);
}

export function AddProvider({ pi }: { readonly pi: WorkspaceId }) {
	const { t } = useMessages(messages);
	const held = useWorkspace(pi, NO_READ);
	// Who may make a model provider in Pi (Present's makes, as Home's Models reads it).
	const makes = useWatch(held.kind === "ready" ? held.held.can.present?.makes : undefined);
	const view = useHeld(ThingKindsView, {}, KINDS);
	const kinds = view.kind === "ready" ? view.held.data.kinds : undefined;
	const maker = makes?.some((kind) => kinds?.[kind]?.implements === ModelProvider.name) === true;
	const [adding, setAdding] = useState(false);
	return (
		<>
			{maker ? (
				<div className={styles.acts}>
					<Button data-tour-sign-in="" hierarchy="secondary" onClick={() => setAdding(true)}>
						{t("addProvider")}
					</Button>
				</div>
			) : null}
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

const NO_READ = [] as const;
const KINDS = ["kinds"] as const;
