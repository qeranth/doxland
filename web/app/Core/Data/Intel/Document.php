<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class Document
{
    private const KEYS = [
        'v', 'engine', 'view', 'kind', 'confidence', 'lang', 'lang_confidence', 'script', 'dir', 'code_lang',
        'stats', 'observations', 'blocks', 'shown', 'truncated', 'degraded',
    ];

    /** @param list<Block> $blocks */
    public function __construct(
        public int $version,
        public int $engine,
        public string $view,
        public Kind $kind,
        public int $confidence,
        public string $lang,
        public int $langConfidence,
        public string $script,
        public string $dir,
        public string $codeLang,
        public Stats $stats,
        public Observations $observations,
        public array $blocks,
        public int $shownLines,
        public int $shownBytes,
        public bool $truncated,
        public ?string $degraded,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, int $maxLines, int $maxBytes): self
    {
        Json::exact($data, self::KEYS, 'document');
        $version = Json::int($data, 'v', Limits::SCHEMA, Limits::SCHEMA);
        $view = Json::enum($data, 'view', Vocabulary::VIEWS);
        $kind = Kind::parse($data['kind']) ?? throw CoreUnavailable::malformed('kind');
        $lang = Json::enum($data, 'lang', Vocabulary::langsWithUndetermined());
        $langConfidence = Json::int($data, 'lang_confidence', 0, Limits::PERCENT_MAX);
        if ($langConfidence < Limits::LANG_SURE && $lang !== Vocabulary::UNDETERMINED) {
            throw CoreUnavailable::malformed('lang');
        }
        $stats = Stats::fromArray(Json::object($data, 'stats'));
        $observations = Observations::fromArray(Json::object($data, 'observations'), $stats);
        $shown = Json::object($data, 'shown');
        Json::exact($shown, ['lines', 'bytes'], 'shown');
        $shownLines = Json::int($shown, 'lines', 0, min($maxLines, Limits::SHOWN_LINES_MAX, $stats->lines));
        $shownBytes = Json::int($shown, 'bytes', 0, min($maxBytes, Limits::SHOWN_BYTES_MAX, $stats->bytes));
        $truncated = Json::bool($data, 'truncated');
        if ($truncated !== ($shownLines < $stats->lines)) {
            throw CoreUnavailable::malformed('truncated');
        }
        $blocks = self::blocks(Json::list($data, 'blocks'), new Scope($view, $kind === Kind::Markdown, $shownLines, $stats->lines));
        if ($view === 'code' && count($blocks) !== ($shownLines === 0 ? 0 : 1)) {
            throw CoreUnavailable::malformed('blocks');
        }
        if ($view === 'code' && $blocks !== [] && ($blocks[0]->from() !== 1 || $blocks[0]->to() !== $shownLines)) {
            throw CoreUnavailable::malformed('blocks');
        }

        return new self(
            $version,
            Json::int($data, 'engine', 1, Limits::ENGINE_MAX),
            $view,
            $kind,
            Json::int($data, 'confidence', 0, Limits::PERCENT_MAX),
            $lang,
            $langConfidence,
            Json::enum($data, 'script', Vocabulary::SCRIPTS),
            Json::enum($data, 'dir', Vocabulary::DIRS),
            Json::enum($data, 'code_lang', Vocabulary::LANGUAGES),
            $stats,
            $observations,
            $blocks,
            $shownLines,
            $shownBytes,
            $truncated,
            Json::nullableEnum($data, 'degraded', Vocabulary::DEGRADED),
        );
    }

    public function text(): ?string
    {
        $endings = $this->observations->lineEndings;
        if ($this->truncated || $this->degraded === 'spans' || $this->kind === Kind::Markdown || $endings === 'mixed') {
            return null;
        }
        $lines = array_fill(0, $this->shownLines, '');
        foreach ($this->blocks as $block) {
            $source = match (true) {
                $block instanceof ParagraphBlock, $block instanceof PreBlock, $block instanceof CodeBlock,
                $block instanceof LogBlock, $block instanceof DiffBlock => $block->lines,
                $block instanceof DataBlock && $block->table === null => $block->lines,
                default => null,
            };
            if ($source === null) {
                return null;
            }
            foreach ($source as $offset => $spans) {
                $lines[$block->from() - 1 + $offset] = self::line($spans);
            }
        }
        $eol = $endings === 'crlf' ? "\r\n" : "\n";
        $text = ($this->observations->bom ? "\u{FEFF}" : '').implode($eol, $lines).($this->observations->finalNewline ? $eol : '');

        return mb_strlen($text, '8bit') === $this->stats->bytes && mb_strlen($text) === $this->stats->chars ? $text : null;
    }

    /**
     * @param  list<mixed>  $items
     * @return list<Block>
     */
    private static function blocks(array $items, Scope $scope): array
    {
        if (count($items) > Limits::BLOCKS_MAX) {
            throw CoreUnavailable::malformed('blocks');
        }
        $blocks = [];
        $previous = 0;
        foreach ($items as $item) {
            $data = Json::asObject($item, 'block');
            $type = Json::enum($data, 'type', Vocabulary::BLOCK_TYPES);
            $allowed = match ($scope->view) {
                'code' => $type === 'code',
                'text' => in_array($type, Vocabulary::TEXT_VIEW_BLOCKS, true),
                default => $scope->markdown || ! in_array($type, Vocabulary::MARKDOWN_BLOCKS, true),
            };
            if (! $allowed) {
                throw CoreUnavailable::malformed('type');
            }
            $block = match ($type) {
                'paragraph' => ParagraphBlock::fromArray($data, $scope),
                'pre' => PreBlock::fromArray($data, $scope),
                'code' => CodeBlock::fromArray($data, $scope),
                'data' => DataBlock::fromArray($data, $scope),
                'log' => LogBlock::fromArray($data, $scope),
                'diff' => DiffBlock::fromArray($data, $scope),
                'heading' => HeadingBlock::fromArray($data, $scope),
                'list' => ListBlock::fromArray($data, $scope),
                'quote' => QuoteBlock::fromArray($data, $scope),
                'rule' => RuleBlock::fromArray($data, $scope),
            };
            if ($block->from() <= $previous) {
                throw CoreUnavailable::malformed('from');
            }
            $previous = $block->to();
            $blocks[] = $block;
        }

        return $blocks;
    }

    /** @param list<list<string>> $spans */
    private static function line(array $spans): string
    {
        $text = '';
        foreach ($spans as $span) {
            $text .= $span[0] === 'x' ? (Markers::char($span[1]) ?? '') : $span[1];
        }

        return $text;
    }
}
