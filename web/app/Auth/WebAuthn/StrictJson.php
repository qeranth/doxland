<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final class StrictJson
{
    private int $offset = 0;

    private readonly int $length;

    private function __construct(
        private readonly string $text,
        private readonly int $maxDepth,
    ) {
        $this->length = mb_strlen($text, '8bit');
    }

    /** @return array<string, mixed> */
    public static function object(string $text, int $maxBytes, int $maxDepth): array
    {
        if ($text === '' || mb_strlen($text, '8bit') > $maxBytes || ! mb_check_encoding($text, 'UTF-8')) {
            throw new PasskeyFailure('json_size');
        }
        $parser = new self($text, $maxDepth);
        $parser->whitespace();
        $value = $parser->value(1);
        $parser->whitespace();
        if ($parser->offset !== $parser->length || ! $value instanceof JsonObject) {
            throw new PasskeyFailure('json_shape');
        }

        return $value->members;
    }

    private function value(int $depth): mixed
    {
        if ($depth > $this->maxDepth) {
            throw new PasskeyFailure('json_depth');
        }
        $char = $this->peek();

        return match (true) {
            $char === '{' => $this->objectValue($depth),
            $char === '[' => $this->arrayValue($depth),
            $char === '"' => $this->string(),
            $char === 't' => $this->literal('true', true),
            $char === 'f' => $this->literal('false', false),
            $char === 'n' => $this->literal('null', null),
            default => $this->number(),
        };
    }

    private function objectValue(int $depth): JsonObject
    {
        $this->offset++;
        $members = [];
        $this->whitespace();
        if ($this->peek() === '}') {
            $this->offset++;

            return new JsonObject($members);
        }
        while (true) {
            $this->whitespace();
            if ($this->peek() !== '"') {
                throw new PasskeyFailure('json_syntax');
            }
            $key = $this->string();
            if (array_key_exists($key, $members)) {
                throw new PasskeyFailure('json_duplicate');
            }
            $this->whitespace();
            $this->expect(':');
            $this->whitespace();
            $members[$key] = $this->value($depth + 1);
            $this->whitespace();
            $char = $this->peek();
            $this->offset++;
            if ($char === '}') {
                return new JsonObject($members);
            }
            if ($char !== ',') {
                throw new PasskeyFailure('json_syntax');
            }
        }
    }

    /** @return list<mixed> */
    private function arrayValue(int $depth): array
    {
        $this->offset++;
        $items = [];
        $this->whitespace();
        if ($this->peek() === ']') {
            $this->offset++;

            return $items;
        }
        while (true) {
            $this->whitespace();
            $items[] = $this->value($depth + 1);
            $this->whitespace();
            $char = $this->peek();
            $this->offset++;
            if ($char === ']') {
                return $items;
            }
            if ($char !== ',') {
                throw new PasskeyFailure('json_syntax');
            }
        }
    }

    private function string(): string
    {
        $this->expect('"');
        $out = '';
        while (true) {
            if ($this->offset >= $this->length) {
                throw new PasskeyFailure('json_syntax');
            }
            $char = $this->text[$this->offset];
            if ($char === '"') {
                $this->offset++;

                return $out;
            }
            if (ord($char) < 0x20) {
                throw new PasskeyFailure('json_syntax');
            }
            if ($char !== '\\') {
                $out .= $char;
                $this->offset++;

                continue;
            }
            $this->offset++;
            $escape = $this->peek();
            $this->offset++;
            $out .= match ($escape) {
                '"' => '"',
                '\\' => '\\',
                '/' => '/',
                'b' => "\x08",
                'f' => "\x0C",
                'n' => "\n",
                'r' => "\r",
                't' => "\t",
                'u' => $this->unicode(),
                default => throw new PasskeyFailure('json_syntax'),
            };
        }
    }

    private function unicode(): string
    {
        $code = $this->hex4();
        if ($code >= 0xD800 && $code <= 0xDBFF) {
            if (mb_substr($this->text, $this->offset, 2, '8bit') !== '\\u') {
                throw new PasskeyFailure('json_surrogate');
            }
            $this->offset += 2;
            $low = $this->hex4();
            if ($low < 0xDC00 || $low > 0xDFFF) {
                throw new PasskeyFailure('json_surrogate');
            }
            $code = 0x10000 + (($code - 0xD800) << 10) + ($low - 0xDC00);
        } elseif ($code >= 0xDC00 && $code <= 0xDFFF) {
            throw new PasskeyFailure('json_surrogate');
        }

        return mb_chr($code, 'UTF-8') ?: throw new PasskeyFailure('json_syntax');
    }

    private function hex4(): int
    {
        $digits = mb_substr($this->text, $this->offset, 4, '8bit');
        if (preg_match('/\A[0-9A-Fa-f]{4}\z/', $digits) !== 1) {
            throw new PasskeyFailure('json_syntax');
        }
        $this->offset += 4;

        return (int) hexdec($digits);
    }

    private function number(): int|float
    {
        if (preg_match('/\G-?(?:0|[1-9][0-9]{0,15})(?:\.[0-9]{1,16})?(?:[eE][+-]?[0-9]{1,3})?/', $this->text, $match, 0, $this->offset) !== 1) {
            throw new PasskeyFailure('json_syntax');
        }
        $this->offset += mb_strlen($match[0], '8bit');
        $value = json_decode($match[0]);

        return is_int($value) || is_float($value) ? $value : throw new PasskeyFailure('json_syntax');
    }

    private function literal(string $word, ?bool $value): ?bool
    {
        if (mb_substr($this->text, $this->offset, mb_strlen($word), '8bit') !== $word) {
            throw new PasskeyFailure('json_syntax');
        }
        $this->offset += mb_strlen($word, '8bit');

        return $value;
    }

    private function whitespace(): void
    {
        while ($this->offset < $this->length && str_contains(" \t\r\n", $this->text[$this->offset])) {
            $this->offset++;
        }
    }

    private function peek(): string
    {
        if ($this->offset >= $this->length) {
            throw new PasskeyFailure('json_syntax');
        }

        return $this->text[$this->offset];
    }

    private function expect(string $char): void
    {
        if ($this->peek() !== $char) {
            throw new PasskeyFailure('json_syntax');
        }
        $this->offset++;
    }
}
