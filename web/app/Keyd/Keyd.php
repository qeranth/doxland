<?php

declare(strict_types=1);

namespace App\Keyd;

interface Keyd
{
    public const MAX_BATCH = 256;

    public function hello(): Hello;

    public function newDataKey(int $domain, string $ref): DataKey;

    /**
     * @param  list<WrappedKey>  $keys
     * @return list<DataKey|null>
     */
    public function unwrap(array $keys): array;

    /**
     * @param  list<WrappedKey>  $keys
     * @return list<WrappedKey|null>
     */
    public function rewrap(array $keys): array;

    public function purposeKey(Purpose $purpose, int $version): ?PurposeKey;

    public function reportUsage(int $generation, int $domain, int $rows): void;
}
