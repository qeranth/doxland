<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Snippet
{
    public const MAX_SEGMENTS = 16;

    public const MAX_MARKS = 3;

    public const MAX_CHARS = 200;

    private const UNSAFE = '/[\p{Cc}\x{00AD}\x{061C}\x{180E}\x{200B}-\x{200F}\x{2028}-\x{202E}\x{2060}-\x{2064}\x{2066}-\x{206F}\x{FEFF}\x{FFF9}-\x{FFFB}]/u';

    /** @param non-empty-list<array{mark: bool, text: string}> $segments */
    private function __construct(public array $segments) {}

    public static function fromJson(mixed $value): ?self
    {
        if ($value === null) {
            return null;
        }
        if (! is_array($value) || ! array_is_list($value) || $value === [] || count($value) > self::MAX_SEGMENTS) {
            throw CoreUnavailable::malformed('snippet');
        }
        $segments = [];
        $marks = 0;
        $chars = 0;
        foreach ($value as $segment) {
            if (! is_array($segment) || ! array_is_list($segment) || count($segment) !== 2) {
                throw CoreUnavailable::malformed('snippet');
            }
            [$class, $text] = $segment;
            if (($class !== 't' && $class !== 'm') || ! is_string($text) || $text === '' || ! mb_check_encoding($text, 'UTF-8')) {
                throw CoreUnavailable::malformed('snippet');
            }
            $chars += mb_strlen($text);
            $marks += $class === 'm' ? 1 : 0;
            if ($chars > self::MAX_CHARS || $marks > self::MAX_MARKS) {
                throw CoreUnavailable::malformed('snippet');
            }
            $segments[] = ['mark' => $class === 'm', 'text' => (string) preg_replace(self::UNSAFE, "\u{FFFD}", $text)];
        }

        return new self($segments);
    }

    public function text(): string
    {
        return implode('', array_map(static fn (array $segment): string => $segment['text'], $this->segments));
    }
}
