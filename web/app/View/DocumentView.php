<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\Intel\Block;
use App\Core\Data\Intel\CodeBlock;
use App\Core\Data\Intel\DataBlock;
use App\Core\Data\Intel\DataError;
use App\Core\Data\Intel\DataTable;
use App\Core\Data\Intel\DiffBlock;
use App\Core\Data\Intel\Document;
use App\Core\Data\Intel\HeadingBlock;
use App\Core\Data\Intel\ListBlock;
use App\Core\Data\Intel\LogBlock;
use App\Core\Data\Intel\ParagraphBlock;
use App\Core\Data\Intel\PreBlock;
use App\Core\Data\Intel\QuoteBlock;
use App\Core\Data\Intel\RuleBlock;
use App\Core\Data\ViewContent;
use Closure;
use Illuminate\Support\HtmlString;
use RuntimeException;

final class DocumentView
{
    public const LINK_REL = 'nofollow ugc noopener noreferrer';

    public const OUTLINE_MIN = 3;

    public const MARKERS = '/[\x{0000}-\x{0008}\x{000B}-\x{001F}\x{007F}-\x{009F}\x{00AD}\x{034F}\x{061C}\x{115F}\x{1160}\x{17B4}\x{17B5}\x{180B}-\x{180F}\x{200B}-\x{200F}\x{2028}-\x{202E}\x{2060}-\x{2064}\x{2066}-\x{206F}\x{3164}\x{FE00}-\x{FE0F}\x{FEFF}\x{FFA0}\x{FFF9}-\x{FFFB}\x{1D173}-\x{1D17A}\x{E0000}-\x{E007F}\x{E0100}-\x{E01EF}]/u';

    public const PROSE_MARKERS = '/[\x{0000}-\x{0008}\x{000B}-\x{001F}\x{007F}-\x{009F}\x{00AD}\x{034F}\x{061C}\x{115F}\x{1160}\x{17B4}\x{17B5}\x{180B}-\x{180F}\x{200B}\x{200E}\x{200F}\x{2028}-\x{202E}\x{2060}-\x{2064}\x{2066}-\x{206F}\x{3164}\x{FE00}-\x{FE0D}\x{FEFF}\x{FFA0}\x{FFF9}-\x{FFFB}\x{1D173}-\x{1D17A}\x{E0000}-\x{E007F}\x{E0100}-\x{E01EF}]/u';

    public const HREF = '/\Ahttps?:\/\/[A-Za-z0-9.-]+(?::[0-9]{1,5})?(?:[\/?#][\x21\x23-\x26\x28-\x3B\x3D\x3F-\x5B\x5D-\x5F\x61-\x7E]*)?\z/';

    private const DATA_LABELS = ['json' => 'JSON', 'yaml' => 'YAML', 'xml' => 'XML', 'csv' => 'CSV', 'tsv' => 'TSV'];

    private const DELIMITERS = [',' => 'comma', ';' => 'semicolon', "\t" => 'tab', '|' => 'pipe'];

    private const HEADINGS = [1 => 'h3', 2 => 'h4', 3 => 'h5'];

    private const RTL = '/[\x{0590}-\x{08FF}\x{FB1D}-\x{FDFF}\x{FE70}-\x{FEFE}\x{10800}-\x{10FFF}\x{1E800}-\x{1EFFF}]/u';

    private const STRONG = '/[\p{L}\x{0590}-\x{08FF}\x{FB1D}-\x{FDFF}\x{FE70}-\x{FEFE}]/u';

    /** @param Closure(string): string $languageName */
    public function __construct(
        private readonly Closure $languageName,
        private readonly bool $wrap,
        private readonly bool $numbers,
        private readonly ?string $codeViewUrl,
    ) {}

    public function render(Document $document): HtmlString
    {
        $html = $this->open($document->view, $document->kind->value, $document->dir);
        if ($document->view === 'code') {
            $first = $document->blocks[0] ?? null;
            $html .= $this->codeView($first instanceof CodeBlock ? $first : null);
        } else {
            foreach ($document->blocks as $block) {
                $html .= $this->block($block);
            }
        }

        return new HtmlString($html.'</div>');
    }

    public function plain(ViewContent $content, string $view, string $kind): HtmlString
    {
        $lines = array_map(static fn (array $line): string => implode('', array_column($line, 1)), $content->lines);
        $html = $this->open($view, $kind, self::direction(implode("\n", $lines)));
        if ($view === 'code') {
            $html .= '<div class="code-box" dir="ltr"'.ScrollBox::attrs()->toHtml().'><table class="paste-code" id="paste-code"><tbody>';
            foreach ($lines as $index => $line) {
                $html .= self::codeRow($index + 1, self::marked($line, false));
            }
            $html .= '</tbody></table></div>';

            return new HtmlString($html.'</div>');
        }
        $paragraph = [];
        foreach ($lines as $index => $line) {
            if (trim($line, " \t") === '') {
                $html .= self::plainParagraph($paragraph);
                $paragraph = [];
            } else {
                $paragraph[$index + 1] = $line;
            }
        }

        return new HtmlString($html.self::plainParagraph($paragraph).'</div>');
    }

    public static function direction(string $text): string
    {
        if (preg_match(self::STRONG, $text, $match) !== 1) {
            return 'ltr';
        }

        return preg_match(self::RTL, $match[0]) === 1 ? 'rtl' : 'ltr';
    }

    public static function safeHref(string $href): bool
    {
        return mb_strlen($href, '8bit') <= 2048 && preg_match(self::HREF, $href) === 1;
    }

    public static function marked(string $text, bool $prose): string
    {
        $escaped = CodeTable::escape($text);

        return preg_replace_callback($prose ? self::PROSE_MARKERS : self::MARKERS, static fn (array $match): string => self::marker($match[0]), $escaped)
            ?? throw new RuntimeException('marker rule failed');
    }

    private function open(string $view, string $kind, string $dir): string
    {
        $code = $view === 'code';

        return '<div class="doc'.($code ? ' doc-code' : '').'" id="doc" data-view="'.CodeTable::escape($view).'" data-kind="'.CodeTable::escape($kind).'" dir="'.CodeTable::escape($dir).'"'
            .($code ? ' data-wrap="'.($this->wrap ? '1' : '0').'" data-numbers="'.($this->numbers ? '1' : '0').'"' : '').' data-user-content>';
    }

    private function block(Block $block): string
    {
        return match (true) {
            $block instanceof ParagraphBlock => $this->paragraph($block),
            $block instanceof PreBlock => $this->pre($block),
            $block instanceof CodeBlock => $this->code($block),
            $block instanceof DataBlock => $this->data($block),
            $block instanceof LogBlock => $this->log($block),
            $block instanceof DiffBlock => $this->diff($block),
            $block instanceof HeadingBlock => $this->heading($block),
            $block instanceof ListBlock => $this->listing($block),
            $block instanceof QuoteBlock => $this->quote($block),
            $block instanceof RuleBlock => '<hr class="b-rule" id="L'.$block->from().'">',
            default => '',
        };
    }

    private function paragraph(ParagraphBlock $block): string
    {
        $attributes = ' class="b-p" dir="'.CodeTable::escape($block->dir).'"'.($block->lang !== null ? ' lang="'.CodeTable::escape($block->lang).'"' : '');
        $joins = $block->reflow ? $block->joins : null;

        return '<p'.$attributes.'>'.$this->proseLines($block->from(), $block->lines, $joins).'</p>';
    }

    private function pre(PreBlock $block): string
    {
        $dir = $block->role === 'indent' ? $block->dir : 'ltr';
        $lines = [];
        foreach ($block->lines as $index => $spans) {
            $lines[] = self::lineSpan($block->from() + $index, '', $this->prose($spans));
        }

        return '<div class="b-pre" data-role="'.CodeTable::escape($block->role).'" dir="'.CodeTable::escape($dir).'"'.ScrollBox::attrs()->toHtml().'><pre class="b-body">'.implode("\n", $lines).'</pre></div>';
    }

    private function code(CodeBlock $block): string
    {
        $meta = self::lineCount($block).($block->source === 'detect' ? ' '.CodeTable::escape(Text::get('public.blocks.auto')) : '');

        return '<figure class="b-code" data-lang="'.CodeTable::escape($block->lang).'">'
            .self::head($block, $this->codeLabel($block->lang, $block->fence), $meta)
            .'<pre class="b-body" dir="ltr"'.ScrollBox::attrs()->toHtml().'><code>'.self::codeLines($block->from(), $block->lines, 0).'</code></pre></figure>';
    }

    private function data(DataBlock $block): string
    {
        $label = self::DATA_LABELS[$block->format] ?? CodeTable::escape($block->format);
        $open = '<figure class="b-data" data-format="'.CodeTable::escape($block->format).'">';
        $table = $block->table;
        if ($table === null) {
            $status = $block->valid ? CodeTable::escape(Text::get('public.blocks.valid')) : ($block->error !== null ? '<a href="#L'.$block->error->line.'">'.CodeTable::escape(self::errorText($block->error)).'</a>' : '');
            $meta = self::lineCount($block).($status !== '' ? ' · '.$status : '');
            $errorLine = ! $block->valid && $block->error !== null ? $block->error->line : 0;

            return $open.self::head($block, $label, $meta)
                .'<pre class="b-body" dir="ltr"'.ScrollBox::attrs()->toHtml().'><code>'.self::codeLines($block->from(), $block->lines, $errorLine).'</code></pre></figure>';
        }

        return $open.self::head($block, $label, self::tableMeta($table)).self::table($table).$this->more($block, $table).'</figure>';
    }

    private function log(LogBlock $block): string
    {
        $meta = [self::lineCount($block)];
        $errors = ($block->levels['error'] ?? 0) + ($block->levels['fatal'] ?? 0);
        $warnings = $block->levels['warn'] ?? 0;
        if ($errors > 0) {
            $meta[] = CodeTable::escape(self::choice('public.blocks.log_summary.errors', $errors));
        }
        if ($warnings > 0) {
            $meta[] = CodeTable::escape(self::choice('public.blocks.log_summary.warnings', $warnings));
        }
        $lines = [];
        foreach ($block->lines as $index => $spans) {
            $inner = '';
            foreach ($spans as $span) {
                $inner .= match ($span[0]) {
                    'ts' => '<span class="lg-ts">'.self::marked($span[1], false).'</span>',
                    'lv' => '<span class="lg-lv lv-'.CodeTable::escape($span[2] ?? '').'">'.self::marked($span[1], false).'</span>',
                    'x' => self::markerHex($span[1]),
                    default => self::marked($span[1], false),
                };
            }
            $lines[] = self::lineSpan($block->from() + $index, '', $inner);
        }

        return '<figure class="b-log">'.self::head($block, CodeTable::escape(Text::get('public.blocks.log')), implode(' · ', $meta))
            .'<pre class="b-body" dir="ltr">'.implode("\n", $lines).'</pre></figure>';
    }

    private function diff(DiffBlock $block): string
    {
        $meta = CodeTable::escape(self::choice('public.blocks.diff_summary.files', $block->files).' · +'.Format::number($block->added).' −'.Format::number($block->removed));
        $lines = [];
        foreach ($block->lines as $index => $spans) {
            $inner = '';
            foreach ($spans as $span) {
                $inner .= $span[0] === 'x' ? self::markerHex($span[1]) : self::marked($span[1], false);
            }
            $lines[] = self::lineSpan($block->from() + $index, 'd-'.($block->ops[$index] ?? 'ctx'), $inner);
        }

        return '<figure class="b-diff">'.self::head($block, CodeTable::escape(Text::get('public.blocks.diff')), $meta)
            .'<pre class="b-body" dir="ltr"'.ScrollBox::attrs()->toHtml().'>'.implode("\n", $lines).'</pre></figure>';
    }

    private function heading(HeadingBlock $block): string
    {
        $tag = self::HEADINGS[$block->level] ?? 'h6';

        return '<'.$tag.' class="b-h" data-level="'.$block->level.'" dir="'.CodeTable::escape($block->dir).'" id="L'.$block->from().'">'.$this->prose($block->spans).'</'.$tag.'>';
    }

    private function listing(ListBlock $block): string
    {
        $tag = $block->ordered ? 'ol' : 'ul';
        $html = '<'.$tag.' class="b-list"'.($block->ordered && $block->start !== null ? ' start="'.$block->start.'"' : '').'>';
        foreach ($block->items as $item) {
            $task = match ($item->task) {
                true => '<span class="task">[x] </span>',
                false => '<span class="task">[ ] </span>',
                null => '',
            };
            $html .= '<li class="b-li d'.$item->depth.'" dir="'.CodeTable::escape($item->dir).'">'.$task.$this->proseLines($item->from, $item->lines, null).'</li>';
        }

        return $html.'</'.$tag.'>';
    }

    private function quote(QuoteBlock $block): string
    {
        return '<blockquote class="b-quote" data-depth="'.$block->depth.'" dir="'.CodeTable::escape($block->dir).'">'.$this->proseLines($block->from(), $block->lines, null).'</blockquote>';
    }

    private function codeView(?CodeBlock $block): string
    {
        if ($block === null) {
            return '<div class="code-box" dir="ltr"'.ScrollBox::attrs()->toHtml().'><table class="paste-code" id="paste-code"><tbody></tbody></table></div>';
        }
        $html = '';
        if (count($block->outline) >= self::OUTLINE_MIN) {
            $entries = [];
            foreach ($block->outline as $entry) {
                $entries[] = '<a href="#L'.$entry->line.'">'.self::marked($entry->name, false).'</a>';
            }
            $html .= '<p class="outline"><span class="meta">'.CodeTable::escape(Text::get('public.code.outline')).'</span> '.implode(' · ', $entries).'</p>';
        }
        $html .= '<div class="code-box" dir="ltr"'.ScrollBox::attrs()->toHtml().'><table class="paste-code" id="paste-code"><tbody>';
        foreach ($block->lines as $index => $spans) {
            $html .= self::codeRow($block->from() + $index, self::codeSpans($spans));
        }

        return $html.'</tbody></table></div>';
    }

    private function codeLabel(string $lang, ?string $fence): string
    {
        if ($lang === 'text') {
            return self::marked($fence !== null && $fence !== '' ? $fence : Text::get('public.blocks.plain_text'), false);
        }

        return self::marked(($this->languageName)($lang), false);
    }

    private function more(DataBlock $block, DataTable $table): string
    {
        if (! $table->truncated && $block->valid) {
            return '';
        }
        $parts = [];
        if ($table->truncated) {
            $parts[] = CodeTable::escape(Text::choice('public.blocks.rows_shown', $table->rows, ['shown' => Format::number(count($table->body)), 'count' => Format::number($table->rows)]));
        }
        if (! $block->valid && $block->error !== null) {
            $parts[] = CodeTable::escape(self::errorText($block->error));
        }
        if ($this->codeViewUrl !== null) {
            $parts[] = '<a href="'.CodeTable::escape($this->codeViewUrl).'">[&nbsp;'.CodeTable::escape(Text::get('public.actions.code_view')).'&nbsp;]</a>';
        }

        return '<p class="b-more meta">'.implode(' · ', $parts).'</p>';
    }

    /**
     * @param  list<list<list<string>>>  $lines
     * @param  list<string>|null  $joins
     */
    private function proseLines(int $from, array $lines, ?array $joins): string
    {
        $html = '';
        foreach ($lines as $index => $spans) {
            if ($index > 0) {
                $html .= $joins === null ? '<br>' : CodeTable::escape($joins[$index - 1] ?? '');
            }
            $html .= self::lineSpan($from + $index, '', $this->prose($spans));
        }

        return $html;
    }

    /** @param list<list<string>> $spans */
    private function prose(array $spans): string
    {
        $html = '';
        foreach ($spans as $span) {
            $text = $span[1];
            $html .= match ($span[0]) {
                'l' => self::safeHref($span[2] ?? '')
                    ? '<a href="'.CodeTable::escape($span[2] ?? '').'" rel="'.self::LINK_REL.'">'.self::marked($span[3] ?? '', false).'</a>'
                    : self::marked($text, false),
                'x' => self::markerHex($text),
                'i' => '<em>'.self::marked($text, true).'</em>',
                'b' => '<strong>'.self::marked($text, true).'</strong>',
                'bi' => '<strong><em>'.self::marked($text, true).'</em></strong>',
                'c' => '<code class="b-ic">'.self::marked($text, true).'</code>',
                default => self::marked($text, true),
            };
        }

        return $html;
    }

    /** @param list<list<string>> $spans */
    private static function codeSpans(array $spans): string
    {
        $html = '';
        foreach ($spans as [$class, $text]) {
            $html .= match ($class) {
                'x' => self::markerHex($text),
                'tx' => self::marked($text, false),
                default => '<span class="t-'.CodeTable::escape($class).'">'.self::marked($text, false).'</span>',
            };
        }

        return $html;
    }

    /** @param list<list<list<string>>> $lines */
    private static function codeLines(int $from, array $lines, int $errorLine): string
    {
        $out = [];
        foreach ($lines as $index => $spans) {
            $number = $from + $index;
            $out[] = self::lineSpan($number, $number === $errorLine ? 'err' : '', self::codeSpans($spans));
        }

        return implode("\n", $out);
    }

    private static function codeRow(int $number, string $inner): string
    {
        return '<tr id="L'.$number.'"><td class="ln"><a href="#L'.$number.'">'.$number.'</a></td><td class="lc">'.$inner.'</td></tr>';
    }

    private static function lineSpan(int $number, string $class, string $inner): string
    {
        return '<span class="ln-t'.($class !== '' ? ' '.CodeTable::escape($class) : '').'" id="L'.$number.'">'.$inner.'</span>';
    }

    private static function head(Block $block, string $label, string $meta): string
    {
        return '<figcaption class="b-head"><span class="b-label">'.$label.'</span><span class="b-meta"> · '.$meta.'</span> '
            .'<button type="button" class="linkish b-copy" data-copy-lines="'.$block->from().'-'.$block->to().'" hidden>[&nbsp;'.CodeTable::escape(Text::get('public.blocks.copy')).'&nbsp;]</button></figcaption>';
    }

    private static function table(DataTable $table): string
    {
        $html = '<div class="b-table"><table class="data-preview sticky">';
        if ($table->head !== null) {
            $html .= '<thead><tr>';
            foreach ($table->head as $cell) {
                $html .= '<th scope="col">'.self::marked($cell, false).'</th>';
            }
            $html .= '</tr></thead>';
        }
        $html .= '<tbody>';
        foreach ($table->body as $row) {
            $html .= '<tr>';
            foreach ($row as $cell) {
                $html .= '<td>'.self::marked($cell, false).'</td>';
            }
            $html .= '</tr>';
        }

        return $html.'</tbody></table></div>';
    }

    private static function tableMeta(DataTable $table): string
    {
        $delimiter = self::DELIMITERS[$table->delimiter] ?? 'comma';

        return CodeTable::escape(implode(' · ', [
            self::choice('public.blocks.rows', $table->rows),
            self::choice('public.blocks.columns', $table->columns),
            Text::get('public.blocks.delimiter', ['name' => Text::get('public.blocks.delimiters.'.$delimiter)]),
        ]));
    }

    private static function errorText(DataError $error): string
    {
        return Text::get('public.blocks.error_at', [
            'line' => Format::number($error->line),
            'column' => Format::number($error->column),
            'error' => Text::get('public.blocks.errors.'.$error->code),
        ]);
    }

    private static function lineCount(Block $block): string
    {
        return CodeTable::escape(self::choice('public.blocks.lines', $block->to() - $block->from() + 1));
    }

    private static function choice(string $key, int $count): string
    {
        return Text::choice($key, $count, ['count' => Format::number($count)]);
    }

    private static function marker(string $character): string
    {
        $code = mb_ord($character, 'UTF-8');

        return '<span class="t-cc">[U+'.sprintf('%04X', is_int($code) ? $code : 0xFFFD).']</span>';
    }

    private static function markerHex(string $hex): string
    {
        return preg_match('/\A[0-9A-F]{4,6}\z/', $hex) === 1 ? '<span class="t-cc">[U+'.$hex.']</span>' : '';
    }

    /** @param array<int, string> $lines */
    private static function plainParagraph(array $lines): string
    {
        if ($lines === []) {
            return '';
        }
        $spans = [];
        foreach ($lines as $number => $line) {
            $spans[] = self::lineSpan($number, '', self::marked($line, false));
        }

        return '<p class="b-p" dir="'.self::direction(implode("\n", $lines)).'">'.implode('<br>', $spans).'</p>';
    }
}
