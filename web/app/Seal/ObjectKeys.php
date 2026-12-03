<?php

declare(strict_types=1);

namespace App\Seal;

use App\Keyd\DataKey;
use App\Keyd\Domain;
use App\Keyd\KeyCache;
use App\Keyd\WrappedKey;
use Illuminate\Support\Facades\DB;

final readonly class ObjectKeys
{
    public function __construct(private KeyCache $keys) {}

    public function findOrCreate(Domain $domain, string $ref): DataKey
    {
        $existing = $this->find($domain, $ref);
        if ($existing !== null) {
            return $existing;
        }
        $fresh = $this->keys->newDataKey($domain, $ref);
        $inserted = DB::affectingStatement(
            'INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES (?, ?, ?, ?) ON CONFLICT (domain, ref) DO NOTHING',
            [$domain->value, $ref, $fresh->wrapped->generation(), self::bytea($fresh->wrapped->wrapped)],
        );
        if ($inserted === 1) {
            return $fresh;
        }

        return $this->find($domain, $ref) ?? throw SealFailure::missingKey();
    }

    public function find(Domain $domain, string $ref): ?DataKey
    {
        $row = DB::selectOne('SELECT wrapped FROM object_keys WHERE domain = ? AND ref = ?', [$domain->value, $ref]);
        $wrapped = is_object($row) ? self::bytes($row->wrapped ?? null) : null;
        if ($wrapped === null || ! WrappedKey::wellFormed($wrapped)) {
            return null;
        }

        return $this->keys->dataKey(new WrappedKey($domain->value, $ref, $wrapped));
    }

    /**
     * @param  list<string>  $refs
     * @return array<string, DataKey>
     */
    public function findMany(Domain $domain, array $refs): array
    {
        $refs = array_values(array_unique($refs));
        if ($refs === []) {
            return [];
        }
        $wrapped = [];
        foreach (array_chunk($refs, 500) as $chunk) {
            $rows = DB::select(
                'SELECT ref, wrapped FROM object_keys WHERE domain = ? AND ref = ANY(?::text[])',
                [$domain->value, '{'.implode(',', array_map(static fn (string $ref): string => '"'.$ref.'"', $chunk)).'}'],
            );
            foreach ($rows as $row) {
                $bytes = is_object($row) ? self::bytes($row->wrapped ?? null) : null;
                $ref = is_object($row) ? ($row->ref ?? null) : null;
                if (is_string($ref) && $bytes !== null && WrappedKey::wellFormed($bytes)) {
                    $wrapped[] = new WrappedKey($domain->value, $ref, $bytes);
                }
            }
        }
        $out = [];
        foreach ($this->keys->dataKeys(...$wrapped) as $index => $key) {
            if ($key !== null) {
                $out[$wrapped[$index]->ref] = $key;
            }
        }

        return $out;
    }

    public function delete(Domain $domain, string $ref): bool
    {
        return DB::delete('DELETE FROM object_keys WHERE domain = ? AND ref = ?', [$domain->value, $ref]) === 1;
    }

    public static function bytes(mixed $value): ?string
    {
        if (is_resource($value)) {
            $value = stream_get_contents($value);
        }

        return is_string($value) ? $value : null;
    }

    public static function bytea(string $bytes): string
    {
        return '\\x'.bin2hex($bytes);
    }
}
