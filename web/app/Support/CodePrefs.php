<?php

declare(strict_types=1);

namespace App\Support;

use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Cookie;

final readonly class CodePrefs
{
    public const MINUTES = 525600;

    private const VALUE = '/\Aw[01]n[01]\z/';

    public function __construct(
        public bool $wrap,
        public bool $numbers,
    ) {}

    /** @return non-empty-string */
    public static function cookieName(bool $secure): string
    {
        return $secure ? '__Host-doxland_code' : 'doxland_code';
    }

    public static function defaults(): self
    {
        return new self(false, true);
    }

    public static function parse(mixed $value): self
    {
        if (! is_string($value) || preg_match(self::VALUE, $value) !== 1) {
            return self::defaults();
        }

        return new self($value[1] === '1', $value[3] === '1');
    }

    public static function fromRequest(Request $request): self
    {
        return self::parse($request->cookies->get(self::cookieName(self::secure())));
    }

    public static function secure(): bool
    {
        return (bool) config('session.secure');
    }

    public function value(): string
    {
        return 'w'.($this->wrap ? '1' : '0').'n'.($this->numbers ? '1' : '0');
    }

    public function cookie(): Cookie
    {
        $secure = self::secure();

        return cookie(self::cookieName($secure), $this->value(), self::MINUTES, '/', null, $secure, true, false, 'lax');
    }
}
