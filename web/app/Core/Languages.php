<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Json;
use App\Core\Data\Language;
use App\Support\ValkeyHealth;
use App\View\Text;
use Illuminate\Contracts\Cache\Repository as Cache;
use Throwable;

final class Languages
{
    public const MAX_LANGUAGES = 512;

    private const CACHE_KEY = 'languages';

    private const STALE_KEY = 'languages:stale';

    private const TTL = 600;

    private const STALE_TTL = 86400;

    /** @var list<Language>|null */
    private ?array $loaded = null;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Cache $cache,
        private readonly ValkeyHealth $valkey,
    ) {}

    /** @return list<Language> */
    public function all(Actor $actor): array
    {
        if ($this->loaded !== null) {
            return $this->loaded;
        }
        $cached = self::parse($this->read(self::CACHE_KEY));
        if ($cached !== null) {
            return $this->loaded = $cached;
        }
        try {
            $response = $this->core->get('/languages', [], $actor);
        } catch (CoreUnavailable $exception) {
            return $this->loaded = $this->stale() ?? throw $exception;
        }
        if (! $response->ok()) {
            return $this->loaded = $this->stale() ?? throw new CoreUnavailable('Languages unavailable.', 'status');
        }
        $languages = self::parse(Json::list($response->json, 'languages'));
        if ($languages === null) {
            throw CoreUnavailable::malformed('languages');
        }
        $rows = array_map(static fn (Language $language): array => ['id' => $language->id, 'name' => $language->name], $languages);
        $this->write(self::CACHE_KEY, $rows, self::TTL);
        $this->write(self::STALE_KEY, $rows, self::STALE_TTL);

        return $this->loaded = $languages;
    }

    /** @return list<Language>|null */
    private static function parse(mixed $rows): ?array
    {
        if (! is_array($rows) || ! array_is_list($rows) || $rows === [] || count($rows) > self::MAX_LANGUAGES) {
            return null;
        }
        $languages = [];
        $seen = [];
        foreach ($rows as $row) {
            try {
                $language = Language::fromArray(Json::asObject($row, 'language'));
            } catch (CoreUnavailable) {
                return null;
            }
            if (isset($seen[$language->id])) {
                return null;
            }
            $seen[$language->id] = true;
            $languages[] = $language;
        }

        return isset($seen['text']) ? $languages : null;
    }

    /** @return list<Language>|null */
    private function stale(): ?array
    {
        return self::parse($this->read(self::STALE_KEY));
    }

    private function read(string $key): mixed
    {
        if (! $this->valkey->available()) {
            return null;
        }
        try {
            return $this->cache->get($key);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return null;
        }
    }

    /** @param list<array{id: string, name: string}> $rows */
    private function write(string $key, array $rows, int $ttl): void
    {
        if (! $this->valkey->available()) {
            return;
        }
        try {
            $this->cache->put($key, $rows, $ttl);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    /** @return list<string> */
    public function ids(Actor $actor): array
    {
        return array_map(static fn (Language $language): string => $language->id, $this->all($actor));
    }

    /** @return array<string, string> */
    public function options(Actor $actor): array
    {
        $options = [];
        foreach ($this->all($actor) as $language) {
            $options[$language->id] = self::display($language->id, $language->name);
        }

        return $options;
    }

    public function name(string $id, Actor $actor): string
    {
        foreach ($this->all($actor) as $language) {
            if ($language->id === $id) {
                return self::display($language->id, $language->name);
            }
        }

        return $id;
    }

    private static function display(string $id, string $name): string
    {
        return $id === 'text' ? Text::get('public.syntax_text') : $name;
    }
}
