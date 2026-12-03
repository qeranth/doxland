<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use App\View\JsonScript;
use Illuminate\Support\HtmlString;

final readonly class PhotoSet
{
    public const PUBLIC = 'public';

    public const E2E = 'e2e';

    public const VARIANTS = ['thumb', 'medium', 'display', 'full'];

    public const STATES = ['pending', 'review', 'public', 'blocked', 'removed'];

    public const HOLD_REASONS = ['document', 'personal_data'];

    public const PASTE_BUCKETS = [1, 2, 4, 8, 16, 24, 32];

    public const MAX = 32;

    public const ALT_MAX_CHARS = 280;

    public const ATT = '/\A[0-9a-f]{32}\z/';

    public const SERVE = '/\A[A-Za-z0-9_-]{22}\z/';

    public const CAP = '/\A[A-Za-z0-9_-]{72}\z/';

    public const MANIFEST = '/\A[A-Za-z0-9_-]{1,52074}\z/';

    /**
     * @param  'public'|'e2e'  $world
     * @param  list<PhotoView>  $items
     */
    public function __construct(
        public string $pasteId,
        public string $world,
        public array $items,
        public ?string $manifest,
    ) {}

    /** @param array<string, mixed> $json */
    public static function from(array $json, PasteMeta $paste): ?self
    {
        $raw = $json['photos'] ?? null;
        if ($raw === null) {
            if ($paste->photoCount > 0 && $paste->status === 'active' && ! $paste->consumed) {
                throw CoreUnavailable::malformed('photos');
            }

            return null;
        }
        $data = Json::asObject($raw, 'photos');
        $world = Json::enum($data, 'world', [self::PUBLIC, self::E2E]);
        if (($world === self::E2E) !== $paste->isProtected()) {
            throw CoreUnavailable::malformed('photos');
        }
        $set = $world === self::E2E ? self::protected($data, $paste) : self::public($data, $paste);

        return $set->items === [] ? null : $set;
    }

    /** @param array<array-key, mixed> $data */
    private static function public(array $data, PasteMeta $paste): self
    {
        Json::exact($data, ['world', 'items'], 'photos');
        $raw = Json::list($data, 'items');
        if (count($raw) > self::MAX) {
            throw CoreUnavailable::malformed('photos');
        }
        $items = [];
        $atts = [];
        $positions = [];
        foreach ($raw as $entry) {
            $item = Json::asObject($entry, 'photo');
            Json::exact($item, ['att', 'position', 'state', 'hold_reason', 'w', 'h', 'alt', 'serve', 'variants', 'sizes'], 'photo');
            $att = Json::string($item, 'att', self::ATT);
            $position = Json::int($item, 'position', 0, self::MAX - 1);
            $state = Json::enum($item, 'state', self::STATES);
            $hold = Json::nullableEnum($item, 'hold_reason', self::HOLD_REASONS);
            $serve = Json::nullableString($item, 'serve', self::SERVE);
            $alt = Json::string($item, 'alt', null, self::ALT_MAX_CHARS);
            $closed = in_array($state, ['blocked', 'removed'], true);
            $listed = Json::list($item, 'variants');
            if ($closed && ($listed !== [] || $alt !== '')) {
                throw CoreUnavailable::malformed('photo');
            }
            $variants = $closed ? [] : self::variantList($listed);
            $sizes = self::sizes(Json::list($item, 'sizes'), $variants, $serve);
            if (isset($atts[$att]) || isset($positions[$position]) || ($state === 'review') !== ($hold !== null)
                || ($state === 'public') !== ($serve !== null) || preg_match('/[\p{Cc}\p{Cf}]/u', $alt) === 1) {
                throw CoreUnavailable::malformed('photo');
            }
            $atts[$att] = true;
            $positions[$position] = true;
            $items[] = new PhotoView($att, $position, self::PUBLIC, $state, $hold, Json::int($item, 'w', 1, 16384), Json::int($item, 'h', 1, 16384), $alt, $variants, $serve, [], $sizes);
        }
        $public = count(array_filter($items, static fn (PhotoView $item): bool => $item->state === 'public'));
        if ($public > $paste->photoCount) {
            throw CoreUnavailable::malformed('photo_count');
        }
        usort($items, static fn (PhotoView $a, PhotoView $b): int => $a->position <=> $b->position);

        return new self($paste->id, self::PUBLIC, $items, null);
    }

    /** @param array<array-key, mixed> $data */
    private static function protected(array $data, PasteMeta $paste): self
    {
        Json::exact($data, ['world', 'manifest', 'slots'], 'photos');
        $manifest = Json::nullableString($data, 'manifest', self::MANIFEST);
        $raw = Json::list($data, 'slots');
        if (! in_array(count($raw), self::PASTE_BUCKETS, true) || count($raw) !== $paste->photoCount || $manifest === null) {
            throw CoreUnavailable::malformed('photos');
        }
        $items = [];
        $atts = [];
        $positions = [];
        foreach ($raw as $entry) {
            $slot = Json::asObject($entry, 'slot');
            Json::exact($slot, ['att', 'position', 'variants'], 'slot');
            $att = Json::string($slot, 'att', self::ATT);
            $position = Json::int($slot, 'position', 0, count($raw) - 1);
            if (isset($atts[$att]) || isset($positions[$position])) {
                throw CoreUnavailable::malformed('slot');
            }
            $atts[$att] = true;
            $positions[$position] = true;
            $caps = [];
            foreach (Json::object($slot, 'variants') as $variant => $value) {
                if (! is_string($variant) || ! in_array($variant, self::VARIANTS, true)) {
                    throw CoreUnavailable::malformed('slot');
                }
                $fetch = Json::asObject($value, 'slot');
                Json::exact($fetch, ['cap', 'len'], 'slot');
                $caps[$variant] = ['cap' => Json::string($fetch, 'cap', self::CAP), 'len' => Json::int($fetch, 'len', 1, 67_108_864)];
            }
            if (! isset($caps['display'])) {
                throw CoreUnavailable::malformed('slot');
            }
            $items[] = new PhotoView($att, $position, self::E2E, 'public', null, null, null, '', array_values(array_intersect(self::VARIANTS, array_keys($caps))), null, $caps);
        }
        usort($items, static fn (PhotoView $a, PhotoView $b): int => $a->position <=> $b->position);

        return new self($paste->id, self::E2E, $items, $manifest);
    }

    /**
     * @param  list<mixed>  $raw
     * @param  list<'thumb'|'medium'|'display'|'full'>  $variants
     * @return list<array{name: 'thumb'|'medium'|'display'|'full', width: int, height: int, path: string|null}>
     */
    private static function sizes(array $raw, array $variants, ?string $serve): array
    {
        if (count($raw) > count(self::VARIANTS) || ($variants === [] && $raw !== [])) {
            throw CoreUnavailable::malformed('sizes');
        }
        $out = [];
        $order = -1;
        foreach ($raw as $value) {
            $entry = Json::asObject($value, 'sizes');
            Json::exact($entry, ['name', 'width', 'height', 'url'], 'sizes');
            $name = Json::enum($entry, 'name', self::VARIANTS);
            $rank = (int) array_search($name, self::VARIANTS, true);
            if ($rank <= $order || ($name !== 'thumb' && ! in_array($name, $variants, true))) {
                throw CoreUnavailable::malformed('sizes');
            }
            $order = $rank;
            $url = Json::nullableString($entry, 'url', null, 2048);
            $path = null;
            if ($url !== null) {
                $expected = '/i/'.$serve.'/'.($name === 'thumb' && ! in_array('thumb', $variants, true) ? 'display' : $name);
                $parts = parse_url($url);
                if ($serve === null || ! is_array($parts) || ! in_array($parts['scheme'] ?? '', ['http', 'https'], true) || ($parts['path'] ?? '') !== $expected
                    || isset($parts['query']) || isset($parts['fragment']) || isset($parts['user']) || isset($parts['pass'])) {
                    throw CoreUnavailable::malformed('sizes');
                }
                $path = $expected;
            }
            $out[] = [
                'name' => $name,
                'width' => Json::int($entry, 'width', 1, 16384),
                'height' => Json::int($entry, 'height', 1, 16384),
                'path' => $path,
            ];
        }
        if ($variants !== [] && ($out === [] || $out[0]['name'] !== 'thumb')) {
            throw CoreUnavailable::malformed('sizes');
        }

        return $out;
    }

    /**
     * @param  list<mixed>  $raw
     * @return list<'thumb'|'medium'|'display'|'full'>
     */
    private static function variantList(array $raw): array
    {
        $out = [];
        foreach ($raw as $value) {
            $variant = match ($value) {
                'thumb' => 'thumb',
                'medium' => 'medium',
                'display' => 'display',
                'full' => 'full',
                default => throw CoreUnavailable::malformed('variants'),
            };
            if (in_array($variant, $out, true)) {
                throw CoreUnavailable::malformed('variants');
            }
            $out[] = $variant;
        }
        if (! in_array('display', $out, true)) {
            throw CoreUnavailable::malformed('variants');
        }

        return array_values(array_intersect(self::VARIANTS, $out));
    }

    public function has(string $att): bool
    {
        foreach ($this->items as $item) {
            if ($item->att === $att) {
                return true;
            }
        }

        return false;
    }

    public function find(int $position): ?PhotoView
    {
        foreach ($this->items as $item) {
            if ($item->position === $position) {
                return $item;
            }
        }

        return null;
    }

    /** @return list<PhotoView> */
    public function visible(bool $owner): array
    {
        return array_values(array_filter($this->items, static fn (PhotoView $item): bool => $item->world === self::E2E
            || $item->state === 'public'
            || ($owner && in_array($item->state, ['pending', 'review', 'blocked'], true))));
    }

    public function island(): HtmlString
    {
        if ($this->world === self::E2E) {
            return JsonScript::encode([
                'world' => self::E2E,
                'manifest' => $this->manifest,
                'slots' => array_map(static fn (PhotoView $item): array => ['att' => $item->att, 'position' => $item->position, 'variants' => $item->caps], $this->items),
            ]);
        }

        return JsonScript::encode([
            'world' => self::PUBLIC,
            'items' => array_map(fn (PhotoView $item): array => [
                'att' => $item->att,
                'position' => $item->position,
                'width' => $item->width,
                'height' => $item->height,
                'caption' => $item->alt,
                'state' => $item->state,
                'variants' => $item->srcset($this->pasteId),
            ], array_values(array_filter($this->items, static fn (PhotoView $item): bool => $item->state === 'public'))),
        ]);
    }
}
