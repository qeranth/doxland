package app

import "doxland/cli/internal/api"

const (
	displayAuto = "auto"
	displayText = "text"
	displayCode = "code"
	hintPlain   = "plain"
)

var errEncryptedAutoSyntax = &usageError{msg: "--syntax auto needs the server to read the content; give encrypted pastes a language id"}

func namesLanguage(syntax string) bool {
	return syntax != "" && syntax != "text" && syntax != "auto"
}

func validDisplayFlag(display string) error {
	if !api.ValidDisplay(display) {
		return usagef("--display must be auto, text or code")
	}
	return nil
}

func displayConflict(display, syntax string) error {
	return usagef("--display %s cannot be combined with --syntax %s: the syntax applies to the code display (use --display code)", display, singleLine(syntax))
}

func resolveDisplay(display, syntax string, explicitSyntax bool) (string, string, error) {
	if display == "" {
		display = displayAuto
		if namesLanguage(syntax) {
			display = displayCode
		}
	}
	switch display {
	case displayAuto, displayText:
		if explicitSyntax && namesLanguage(syntax) {
			return "", "", displayConflict(display, syntax)
		}
		if display == displayAuto && syntax == "auto" {
			return display, syntax, nil
		}
		return display, "text", nil
	case displayCode:
		return display, syntax, nil
	default:
		return "", "", validDisplayFlag(display)
	}
}

func sealedHint(display, syntax string) string {
	switch display {
	case displayText:
		return hintPlain
	case displayCode:
		return syntax
	default:
		return displayAuto
	}
}

func hintDisplay(hint string) (string, string) {
	switch hint {
	case hintPlain:
		return displayText, "text"
	case "", "auto", "text":
		return displayAuto, "text"
	default:
		return displayCode, hint
	}
}
