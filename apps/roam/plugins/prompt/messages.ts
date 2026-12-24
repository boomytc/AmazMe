// The prompt plugin's texts people see.

import { promptPlugin } from "./plugin.ts";

/** The prompt plugin's texts, by key. */
export const messages = promptPlugin.messages({
	en: {
		kindTitle: "Instructions",
		// What hiding the AGENTS.md files from above means at a place (`thingPage`'s `hiddenLine`).
		agentsFilesHidden: "Disabled here: no AGENTS.md files are read here and below.",
		tickRead: "Read",
		tickEdit: "Edit",
		text: "What should agents do here?",
		autosave: "Changes save automatically.",

		retry: "Retry",
		empty: "No instructions yet.",
		saving: "Saving…",
		saved: "Saved",
		agentsFilesTitle: "AGENTS.md files",
		agentsFilesNote:
			"On each machine, AmazMe looks in ~/.config/amazme/ first. It checks ~/.config/pi/ only if the first folder has no instruction file. It then adds instructions from parent folders down to the working folder.",
		agentsFilesReading: "Reading…",
		agentsFilesNone: "No AGENTS.md files apply here.",
		agentsFilesFailed: "The AGENTS.md files couldn't be read.",
		agentsFilesOther: "A nearer AGENTS.md files setting applies here.",
		agentsFilesDenied: "The AGENTS.md files on this machine can't be shown.",
		agentsFilesNowhere: "This session works on no machine.",
		agentsFilesSession: "Files for this session",
		agentsFilesNew: "Files for new sessions",
		// The home folder's file, on each machine: not "global", which names the top place.
		serverGlobal: "Home folder on the AmazMe server",
		machineGlobal: "Home folder on the session's machine",
		workingFolder: "Working folder and parents",
		skillsTitle: "Skills",
		// What hiding the skills from above means at a place (`thingPage`'s `hiddenLine`).
		skillsHidden: "Disabled here: no skills are offered here and below.",
		skillsNote:
			"On the session's machine, project skills take priority when names match. Each search starts in .amazme/skills (project) or ~/.config/amazme/skills (home), followed by Pi and then .agents folders.",
		user: "Home folder skills",
		project: "Project skills",
		skillsReading: "Reading…",
		skillsNone: "No skills apply here.",
		skillsFailed: "The skills couldn't be read.",
		skillsOther: "A nearer skills setting applies here.",
		skillsDenied: "The skills on this machine can't be shown.",
		skillsNowhere: "This session works on no machine.",
		skillsSession: "Skills for this session",
		skillsNew: "Skills for new sessions",
		skillsSkipped: "Skipped skills",
		skillMentionOnly: "Only when invoked with /.",
		skillNameUnusable: "Its name is too long for a slash command.",
		noDescription: "No description.",
		nameTaken: (by: string) => `Its name is taken by ${by}.`,
		skillMention: "skill",
		templatesTitle: "Prompt templates",
		// What hiding the prompt templates from above means at a place (`thingPage`'s `hiddenLine`).
		templatesHidden: "Disabled here: no prompt templates are offered here and below.",
		templatesNote:
			"Type / at the start of a message to choose a template on the session's machine. Project templates take priority when names match. AmazMe checks .amazme/prompts before .pi/prompts and ~/.config/amazme/prompts before ~/.config/pi/prompts.",
		templatesUser: "Home folder templates",
		templatesProject: "Project templates",
		templatesReading: "Reading…",
		templatesNone: "No prompt templates apply here.",
		templatesFailed: "The prompt templates couldn't be read.",
		templatesOther: "A nearer prompt templates setting applies here.",
		templatesDenied: "The prompt templates on this machine can't be shown.",
		templatesNowhere: "This session works on no machine.",
		templatesSession: "Templates for this session",
		templatesNew: "Templates for new sessions",
		templatesSkipped: "Skipped templates",
		templateNameUnusable: "Its name can't be typed after / (it holds a space, or is empty).",
		templateNameCommand: (name: string) => `/${name} is the composer's own command.`,
		argumentHint: (hint: string) => `Arguments: ${hint}`,
	},
});
