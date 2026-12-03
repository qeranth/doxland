package app

import (
	"fmt"
	"slices"
	"strings"
)

func valueFlags() ([]flagDoc, map[string][]string) {
	var out []flagDoc
	choices := map[string][]string{}
	seen := map[string]bool{}
	add := func(f flagDoc) {
		if f.arg == "" || seen[f.name] {
			return
		}
		seen[f.name] = true
		out = append(out, f)
		if len(f.choices) > 0 {
			choices[f.name] = f.choices
		}
	}
	for _, f := range commonFlags {
		add(f)
	}
	for i := range commandDocs {
		for _, f := range commandDocs[i].flags {
			add(f)
		}
	}
	return out, choices
}

func dashed(flags []flagDoc) string {
	names := make([]string, len(flags))
	for i, f := range flags {
		names[i] = "--" + f.name
	}
	return strings.Join(names, " ")
}

func bashCompletion() string {
	var b strings.Builder
	values, choices := valueFlags()
	common := dashed(commonFlags)
	b.WriteString("_doxland() {\n")
	b.WriteString("  local cur=\"${COMP_WORDS[COMP_CWORD]}\" prev=\"\" cmd=\"\" sub=\"\" i w\n")
	b.WriteString("  ((COMP_CWORD > 0)) && prev=\"${COMP_WORDS[COMP_CWORD - 1]}\"\n")
	b.WriteString("  if [[ \"$cur\" == \"=\" ]]; then cur=\"\"; fi\n")
	b.WriteString("  if [[ \"$prev\" == \"=\" && COMP_CWORD -gt 1 ]]; then prev=\"${COMP_WORDS[COMP_CWORD - 2]}\"; fi\n")
	b.WriteString("  for ((i = 1; i < COMP_CWORD; i++)); do\n")
	b.WriteString("    w=\"${COMP_WORDS[i]}\"\n")
	b.WriteString("    case \"$w\" in\n")
	fmt.Fprintf(&b, "      %s) ((i++)) ;;\n", strings.ReplaceAll(dashed(values), " ", "|"))
	b.WriteString("      -*) ;;\n")
	b.WriteString("      *) if [[ -z \"$cmd\" ]]; then cmd=\"$w\"; elif [[ -z \"$sub\" ]]; then sub=\"$w\"; fi ;;\n")
	b.WriteString("    esac\n")
	b.WriteString("  done\n")
	var overrides strings.Builder
	for i := range commandDocs {
		for _, f := range commandDocs[i].flags {
			if len(f.choices) > 0 && !slices.Equal(f.choices, choices[f.name]) {
				fmt.Fprintf(&overrides, "    \"%s --%s\") mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\"); return ;;\n", commandDocs[i].name, f.name, strings.Join(f.choices, " "))
			}
		}
	}
	if overrides.Len() > 0 {
		b.WriteString("  case \"$cmd $prev\" in\n")
		b.WriteString(overrides.String())
		b.WriteString("  esac\n")
	}
	b.WriteString("  case \"$prev\" in\n")
	names := make([]string, 0, len(choices))
	for name := range choices {
		names = append(names, name)
	}
	slices.Sort(names)
	for _, name := range names {
		fmt.Fprintf(&b, "    --%s) mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\"); return ;;\n", name, strings.Join(choices[name], " "))
	}
	plain := make([]flagDoc, 0, len(values))
	for _, f := range values {
		if len(f.choices) == 0 {
			plain = append(plain, f)
		}
	}
	fmt.Fprintf(&b, "    %s) COMPREPLY=(); return ;;\n", strings.ReplaceAll(dashed(plain), " ", "|"))
	b.WriteString("  esac\n")
	b.WriteString("  if [[ -z \"$cmd\" ]]; then\n")
	fmt.Fprintf(&b, "    if [[ \"$cur\" == -* ]]; then mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\"); else mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\"); fi\n",
		common+" --help", strings.Join(commandNames(), " "))
	b.WriteString("    return\n")
	b.WriteString("  fi\n")
	b.WriteString("  case \"$cmd\" in\n")
	for i := range commandDocs {
		c := &commandDocs[i]
		flags := strings.TrimSpace(dashed(c.flags) + " " + common + " --help")
		fmt.Fprintf(&b, "    %s)\n", c.name)
		fmt.Fprintf(&b, "      if [[ \"$cur\" == -* ]]; then mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\"); return; fi\n", flags)
		switch c.argument {
		case argFiles:
			b.WriteString("      compopt -o filenames 2> /dev/null; mapfile -t COMPREPLY < <(compgen -f -- \"$cur\")\n")
		case argAction:
			fmt.Fprintf(&b, "      if [[ -z \"$sub\" ]]; then mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\"); elif [[ \"$sub\" == set || \"$sub\" == unset ]] && [[ \"$prev\" == \"$sub\" ]]; then mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\"); fi\n",
				strings.Join(c.actions, " "), strings.Join(c.keys, " "))
		case argShell:
			fmt.Fprintf(&b, "      [[ -z \"$sub\" ]] && mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\")\n", strings.Join(shellChoices, " "))
		case argCommand:
			fmt.Fprintf(&b, "      [[ -z \"$sub\" ]] && mapfile -t COMPREPLY < <(compgen -W %q -- \"$cur\")\n", strings.Join(commandNames(), " "))
		}
		b.WriteString("      ;;\n")
	}
	b.WriteString("  esac\n")
	b.WriteString("}\n")
	b.WriteString("complete -F _doxland doxland\n")
	return b.String()
}

func zshEscape(s string) string {
	return strings.NewReplacer(`\`, `\\`, `[`, `\[`, `]`, `\]`, `:`, `\:`, `'`, `'\''`).Replace(s)
}

func zshFlag(f flagDoc) string {
	if f.arg == "" {
		return "'--" + f.name + "[" + zshEscape(f.help) + "]'"
	}
	action := " "
	if len(f.choices) > 0 {
		action = "(" + strings.Join(f.choices, " ") + ")"
	}
	return "'--" + f.name + "=[" + zshEscape(f.help) + "]:" + zshEscape(f.arg) + ":" + action + "'"
}

func zshCompletion() string {
	var b strings.Builder
	b.WriteString("#compdef doxland\n\n")
	b.WriteString("_doxland() {\n")
	b.WriteString("  local curcontext=\"$curcontext\" state line\n")
	b.WriteString("  typeset -A opt_args\n")
	b.WriteString("  local -a common\n")
	b.WriteString("  common=(\n")
	for _, f := range commonFlags {
		b.WriteString("    " + zshFlag(f) + "\n")
	}
	b.WriteString("  )\n")
	b.WriteString("  _arguments -C \"${common[@]}\" '1:command:->command' '*::argument:->argument' && return\n")
	b.WriteString("  case $state in\n")
	b.WriteString("    command)\n")
	b.WriteString("      local -a cmds\n")
	b.WriteString("      cmds=(\n")
	for i := range commandDocs {
		c := &commandDocs[i]
		b.WriteString("        '" + zshEscape(c.name) + ":" + zshEscape(c.summary) + "'\n")
	}
	b.WriteString("      )\n")
	b.WriteString("      _describe -t commands 'doxland command' cmds\n")
	b.WriteString("      ;;\n")
	b.WriteString("    argument)\n")
	b.WriteString("      case $line[1] in\n")
	for i := range commandDocs {
		c := &commandDocs[i]
		fmt.Fprintf(&b, "        %s)\n          _arguments \"${common[@]}\"", c.name)
		for _, f := range c.flags {
			b.WriteString(" \\\n            " + zshFlag(f))
		}
		switch c.argument {
		case argFiles:
			b.WriteString(" \\\n            '*:file:_files'")
		case argRef:
			b.WriteString(" \\\n            '1:paste URL or id: '")
		case argAction:
			fmt.Fprintf(&b, " \\\n            '1:action:(%s)' \\\n            '2:key:(%s)'", strings.Join(c.actions, " "), strings.Join(c.keys, " "))
		case argShell:
			fmt.Fprintf(&b, " \\\n            '1:shell:(%s)'", strings.Join(shellChoices, " "))
		case argCommand:
			fmt.Fprintf(&b, " \\\n            '1:command:(%s)'", strings.Join(commandNames(), " "))
		}
		b.WriteString("\n          ;;\n")
	}
	b.WriteString("      esac\n")
	b.WriteString("      ;;\n")
	b.WriteString("  esac\n")
	b.WriteString("}\n\n")
	b.WriteString("_doxland \"$@\"\n")
	return b.String()
}

func fishQuote(s string) string {
	return "'" + strings.NewReplacer(`\`, `\\`, `'`, `\'`).Replace(s) + "'"
}

func fishFlag(b *strings.Builder, condition string, f flagDoc) {
	b.WriteString("complete -c doxland")
	if condition != "" {
		b.WriteString(" -n " + fishQuote(condition))
	}
	b.WriteString(" -l " + f.name)
	if f.arg != "" {
		b.WriteString(" -x")
		if len(f.choices) > 0 {
			b.WriteString(" -a " + fishQuote(strings.Join(f.choices, " ")))
		}
	}
	b.WriteString(" -d " + fishQuote(f.help) + "\n")
}

func fishCompletion() string {
	var b strings.Builder
	b.WriteString("complete -c doxland -f\n")
	for _, f := range commonFlags {
		fishFlag(&b, "", f)
	}
	for i := range commandDocs {
		c := &commandDocs[i]
		fmt.Fprintf(&b, "complete -c doxland -n __fish_use_subcommand -a %s -d %s\n", c.name, fishQuote(c.summary))
	}
	for i := range commandDocs {
		c := &commandDocs[i]
		cond := "__fish_seen_subcommand_from " + c.name
		for _, f := range c.flags {
			fishFlag(&b, cond, f)
		}
		switch c.argument {
		case argFiles:
			fmt.Fprintf(&b, "complete -c doxland -n %s -F\n", fishQuote(cond))
		case argAction:
			actions := strings.Join(c.actions, " ")
			fmt.Fprintf(&b, "complete -c doxland -n %s -a %s\n", fishQuote(cond+"; and not __fish_seen_subcommand_from "+actions), fishQuote(actions))
			fmt.Fprintf(&b, "complete -c doxland -n %s -a %s\n", fishQuote(cond+"; and __fish_seen_subcommand_from set unset"), fishQuote(strings.Join(c.keys, " ")))
		case argShell:
			fmt.Fprintf(&b, "complete -c doxland -n %s -a %s\n", fishQuote(cond), fishQuote(strings.Join(shellChoices, " ")))
		case argCommand:
			fmt.Fprintf(&b, "complete -c doxland -n %s -a %s\n", fishQuote(cond), fishQuote(strings.Join(commandNames(), " ")))
		}
	}
	return b.String()
}
