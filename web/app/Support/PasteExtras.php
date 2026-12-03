<?php

declare(strict_types=1);

namespace App\Support;

use App\Core\Actor;
use App\Core\CrewsApi;
use App\Core\Data\Json;
use App\Core\Data\PhotoSet;
use App\Core\Data\RankTier;
use App\Core\Data\Viewer;
use App\Core\MediaApi;
use Illuminate\Contracts\Session\Session;
use JsonException;
use Throwable;

final readonly class PasteExtras
{
    public const MAX_ATTACHMENTS_BYTES = 65_536;

    public const PER_PASTE = ['user' => 8, 'rich' => 16, 'elite' => 24];

    public const ITEM_KEYS = ['att_id', 'position', 'uploads', 'upload', 'alt'];

    public function __construct(
        private MediaApi $media,
        private CrewsApi $crews,
        private Metrics $metrics,
    ) {}

    /** @return list<array{position: int, att_id?: string, uploads?: list<string>, upload?: string, alt?: string}>|false */
    public static function attachments(mixed $raw): array|false
    {
        if ($raw === null || $raw === '') {
            return [];
        }
        if (! is_string($raw) || mb_strlen($raw, '8bit') > self::MAX_ATTACHMENTS_BYTES) {
            return false;
        }
        try {
            $decoded = json_decode($raw, true, 4, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return false;
        }
        if (! is_array($decoded) || ! array_is_list($decoded) || count($decoded) > PhotoSet::MAX) {
            return false;
        }
        $out = [];
        $atts = [];
        $positions = [];
        foreach ($decoded as $item) {
            $clean = is_array($item) ? self::item($item) : null;
            if ($clean === null || isset($positions[$clean['position']]) || (isset($clean['att_id']) && isset($atts[$clean['att_id']]))) {
                return false;
            }
            $positions[$clean['position']] = true;
            if (isset($clean['att_id'])) {
                $atts[$clean['att_id']] = true;
            }
            $out[] = $clean;
        }

        return $out;
    }

    public static function manifest(mixed $raw): string|false|null
    {
        if ($raw === null || $raw === '') {
            return null;
        }

        return is_string($raw) && preg_match(PhotoSet::MANIFEST, $raw) === 1 ? $raw : false;
    }

    public static function crewEntry(mixed $raw): string|false|null
    {
        if ($raw === null || $raw === '') {
            return null;
        }

        return is_string($raw) && preg_match(Viewer::CREW_ENTRY, $raw) === 1 ? $raw : false;
    }

    public static function crewId(mixed $raw): string|false|null
    {
        if ($raw === null || $raw === '') {
            return null;
        }

        return is_string($raw) && preg_match(Json::UUID, $raw) === 1 ? $raw : false;
    }

    public static function perPaste(RankTier $tier): int
    {
        return self::PER_PASTE[$tier->tier] ?? 0;
    }

    public static function bucket(int $photos, int $cap): ?int
    {
        foreach (PhotoSet::PASTE_BUCKETS as $bucket) {
            if ($bucket >= $photos) {
                return $bucket > $cap && $photos <= $cap ? $cap : ($bucket <= $cap ? $bucket : null);
            }
        }

        return null;
    }

    /** @return array{world: 'e2e'|'public', max: int, start_url: string, allowance: array{e2e: int, public: int}|null, public_off: bool}|null */
    public function formPhotos(Actor $actor, RankTier $tier, bool $protected): ?array
    {
        if (! $actor->isUser()) {
            return null;
        }
        $max = self::perPaste($tier);

        return [
            'world' => $protected ? 'e2e' : 'public',
            'max' => $max,
            'start_url' => route('uploads.start'),
            'allowance' => $this->allowance($actor, $max),
            'public_off' => config('doxland.public_photos') !== 'on',
        ];
    }

    /** @return array{tag: string, id: string, epoch: int, can_members: bool, root?: string}|null */
    public function formCrew(Session $session, Actor $actor): ?array
    {
        if (! $actor->isUser()) {
            return null;
        }
        $tag = $this->crews->myTag($session, $actor);
        if ($tag === null) {
            return null;
        }
        try {
            $loaded = $this->crews->crew($actor, $tag);
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'form_crew', $exception);

            return null;
        }
        if ($loaded === null || ! $loaded['viewer']->isMember() || $loaded['crew']->state !== 'active') {
            return null;
        }

        return ['tag' => $tag, 'id' => $loaded['crew']->id, 'epoch' => $loaded['viewer']->keyEpoch, 'can_members' => ! $loaded['viewer']->rotationDue];
    }

    /** @return array{e2e: int, public: int}|null */
    private function allowance(Actor $actor, int $max): ?array
    {
        try {
            $left = $this->media->allowance($actor);
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'photo_allowance', $exception);

            return null;
        }
        if ($left === null) {
            return null;
        }
        $e2e = 0;
        for ($n = 1; $n <= $max; $n++) {
            $bucket = self::bucket($n, $max);
            if ($bucket !== null && $bucket <= $left['slots']) {
                $e2e = $n;
            }
        }

        return ['e2e' => $e2e, 'public' => min($max, $left['photos'])];
    }

    /**
     * @param  array<array-key, mixed>  $item
     * @return array{position: int, att_id?: string, uploads?: list<string>, upload?: string, alt?: string}|null
     */
    private static function item(array $item): ?array
    {
        foreach (array_keys($item) as $key) {
            if (! is_string($key) || ! in_array($key, self::ITEM_KEYS, true)) {
                return null;
            }
        }
        $position = $item['position'] ?? null;
        if (! is_int($position) || $position < 0 || $position >= PhotoSet::MAX) {
            return null;
        }
        $clean = ['position' => $position];
        if (array_key_exists('att_id', $item)) {
            if (! is_string($item['att_id']) || preg_match(PhotoSet::ATT, $item['att_id']) !== 1) {
                return null;
            }
            $clean['att_id'] = $item['att_id'];
        }
        if (array_key_exists('uploads', $item)) {
            $uploads = $item['uploads'];
            if (! is_array($uploads) || ! array_is_list($uploads) || $uploads === [] || count($uploads) > 4 || ! isset($clean['att_id'])) {
                return null;
            }
            foreach ($uploads as $upload) {
                if (! is_string($upload) || preg_match(Json::UUID, $upload) !== 1) {
                    return null;
                }
            }
            if (count(array_unique($uploads)) !== count($uploads)) {
                return null;
            }
            $clean['uploads'] = $uploads;
        }
        if (array_key_exists('upload', $item)) {
            if (! is_string($item['upload']) || preg_match(Json::UUID, $item['upload']) !== 1 || isset($clean['att_id']) || isset($clean['uploads'])) {
                return null;
            }
            $clean['upload'] = $item['upload'];
        }
        if (array_key_exists('alt', $item)) {
            $alt = TextField::line($item['alt'], 0, PhotoSet::ALT_MAX_CHARS);
            if (! $alt->ok() || isset($clean['uploads'])) {
                return null;
            }
            $clean['alt'] = (string) $alt->value;
        }
        if (! isset($clean['att_id']) && ! isset($clean['upload'])) {
            return null;
        }

        return $clean;
    }
}
