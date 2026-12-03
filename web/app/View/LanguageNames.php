<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Actor;
use App\Core\CoreUnavailable;
use App\Core\Languages;
use Closure;
use Illuminate\Http\Request;

final class LanguageNames
{
    /** @var array<string, string>|null */
    private ?array $names = null;

    public function __construct(
        private readonly Languages $languages,
        private readonly Request $request,
    ) {}

    public function name(string $id): string
    {
        if ($id === 'text') {
            return Text::get('public.syntax_text');
        }
        if ($this->names === null) {
            try {
                $this->names = $this->languages->options(Actor::fromRequest($this->request));
            } catch (CoreUnavailable) {
                $this->names = [];
            }
        }

        return $this->names[$id] ?? $id;
    }

    /** @return Closure(string): string */
    public function resolver(): Closure
    {
        return $this->name(...);
    }
}
