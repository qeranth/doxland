<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Document;
use App\Core\Data\Intel\Vocabulary;

final readonly class ViewContent
{
    /**
     * @param  'document'|'plain'|'encrypted'  $mode
     * @param  list<list<array{0: string, 1: string}>>  $lines
     */
    public function __construct(
        public string $mode,
        public array $lines,
        public bool $truncated,
        public ?string $envelope,
        public ?string $view = null,
        public ?Document $document = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, int $maxLines, int $maxBytes): self
    {
        $mode = Json::enum($data, 'mode', ['document', 'encrypted']);
        if ($mode === 'encrypted') {
            Json::exact($data, ['mode', 'envelope'], 'content');

            return new self($mode, [], false, Json::string($data, 'envelope', null, 2_097_152));
        }
        Json::exact($data, ['mode', 'view', 'document'], 'content');
        $view = Json::enum($data, 'view', Vocabulary::VIEWS);
        $document = Document::fromArray(Json::object($data, 'document'), $maxLines, $maxBytes);
        if ($document->view !== $view) {
            throw CoreUnavailable::malformed('view');
        }

        return new self($mode, [], $document->truncated, null, $view, $document);
    }

    /** @param array<array-key, mixed> $data */
    public static function plain(array $data, int $maxLines): self
    {
        Json::enum($data, 'mode', ['plain']);
        $classes = array_fill_keys(Vocabulary::CLASSES, true);
        $raw = Json::list($data, 'lines');
        if (count($raw) > $maxLines) {
            throw CoreUnavailable::malformed('lines');
        }
        $lines = [];
        foreach ($raw as $line) {
            if (! is_array($line) || ! array_is_list($line)) {
                throw CoreUnavailable::malformed('lines');
            }
            $segments = [];
            foreach ($line as $segment) {
                if (! is_array($segment) || count($segment) !== 2 || ! isset($segment[0], $segment[1])) {
                    throw CoreUnavailable::malformed('segment');
                }
                [$class, $text] = $segment;
                if (! is_string($class) || ! is_string($text) || str_contains($text, "\n")) {
                    throw CoreUnavailable::malformed('segment');
                }
                $segments[] = [isset($classes[$class]) ? $class : 'tx', $text];
            }
            $lines[] = $segments;
        }

        return new self('plain', $lines, Json::bool($data, 'truncated'), null);
    }

    public static function fromText(string $text, int $maxLines, int $maxBytes): self
    {
        $lines = [];
        $offset = 0;
        $length = mb_strlen($text, '8bit');
        while ($offset < $length) {
            $end = mb_strpos($text, "\n", $offset, '8bit');
            $next = $end === false ? $length : $end + 1;
            if (count($lines) >= $maxLines || $next - ($end === false ? 0 : 1) > $maxBytes) {
                if ($lines === [] && $maxLines > 0) {
                    $lines[] = [['tx', mb_strcut($text, 0, $maxBytes, 'UTF-8')]];
                }

                return new self('plain', $lines, true, null);
            }
            $line = mb_substr($text, $offset, $next - $offset - ($end === false ? 0 : 1), '8bit');
            if (str_ends_with($line, "\r")) {
                $line = mb_substr($line, 0, -1, '8bit');
            }
            $lines[] = [['tx', $line]];
            $offset = $next;
        }

        return new self('plain', $lines, false, null);
    }
}
