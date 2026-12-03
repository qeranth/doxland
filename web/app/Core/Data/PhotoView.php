<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class PhotoView
{
    /**
     * @param  'public'|'e2e'  $world
     * @param  'pending'|'review'|'public'|'blocked'|'removed'  $state
     * @param  'document'|'personal_data'|null  $holdReason
     * @param  list<'thumb'|'medium'|'display'|'full'>  $variants
     * @param  array<string, array{cap: string, len: int}>  $caps
     * @param  list<array{name: 'thumb'|'medium'|'display'|'full', width: int, height: int, path: string|null}>  $sizes
     */
    public function __construct(
        public string $att,
        public int $position,
        public string $world,
        public string $state,
        public ?string $holdReason,
        public ?int $width,
        public ?int $height,
        public string $alt,
        public array $variants,
        public ?string $serve,
        public array $caps,
        public array $sizes = [],
    ) {}

    public function isPublic(): bool
    {
        return $this->world === PhotoSet::PUBLIC && $this->state === 'public' && $this->serve !== null;
    }

    public function isHeld(): bool
    {
        return $this->world === PhotoSet::PUBLIC && ($this->state === 'pending' || $this->state === 'review');
    }

    /** @return list<array{name: 'thumb'|'medium'|'display'|'full', width: int, height: int, url: string}> */
    public function srcset(string $pasteId): array
    {
        $out = [];
        $seen = [];
        foreach ($this->sizes as $size) {
            $url = $this->isPublic() ? $size['path'] : ($this->isHeld() ? route('paste.photo.held', ['id' => $pasteId, 'position' => $this->position, 'variant' => $size['name']], false) : null);
            if ($url === null || isset($seen[$url])) {
                continue;
            }
            $seen[$url] = true;
            $out[] = ['name' => $size['name'], 'width' => $size['width'], 'height' => $size['height'], 'url' => $url];
        }

        return $out;
    }

    /** @return array<string, string> */
    public function sources(string $pasteId): array
    {
        $out = [];
        foreach ($this->variants as $variant) {
            if ($this->isPublic()) {
                $out[$variant] = '/i/'.$this->serve.'/'.$variant;
            } elseif ($this->isHeld()) {
                $out[$variant] = route('paste.photo.held', ['id' => $pasteId, 'position' => $this->position, 'variant' => $variant], false);
            }
        }

        return $out;
    }
}
