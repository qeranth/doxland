<?php

declare(strict_types=1);

namespace Tests\Unit\Seal;

use App\Keyd\DataKey;
use App\Keyd\Hello;
use App\Keyd\KeyCache;
use App\Keyd\Keyd;
use App\Keyd\Purpose as KeyPurpose;
use App\Keyd\PurposeKey;
use App\Seal\Layout;
use App\Seal\Purpose;
use App\Seal\Sealer;
use App\Seal\SealFailure;
use App\Seal\Tags;
use LogicException;
use PHPUnit\Framework\TestCase;

final class StorageVectorsTest extends TestCase
{
    public function test_every_dxs1_vector_seals_and_opens_byte_for_byte(): void
    {
        $vectors = self::vectors();
        $cases = self::list($vectors['dxs1'] ?? null);
        $this->assertGreaterThan(300, count($cases));
        foreach ($cases as $case) {
            $name = self::str($case, 'label').' '.self::str($case, 'case');
            $layout = self::layout($vectors, self::int($case, 'purpose'), self::str($case, 'table'), self::str($case, 'column'));
            $key = self::bin($case, 'key');
            $row = self::str($case, 'row');
            $version = self::int($case, 'version');
            $nonce = self::bin($case, 'nonce');
            if (! array_key_exists('data', $case)) {
                $data = '';
                for ($i = 0, $length = self::int($case, 'data_len'); $i < $length; $i++) {
                    $data .= chr($i % 251);
                }
                $sealed = Sealer::sealAs($layout, $key, $row, $version, $data, $nonce);
                $this->assertSame(self::int($case, 'sealed_len'), mb_strlen($sealed, '8bit'), $name);
                $head = self::str($case, 'sealed_head');
                $tail = self::str($case, 'sealed_tail');
                $this->assertSame($head, mb_substr(bin2hex($sealed), 0, mb_strlen($head, '8bit'), '8bit'), $name);
                $this->assertSame($tail, mb_substr(bin2hex($sealed), -mb_strlen($tail, '8bit'), null, '8bit'), $name);
                $this->assertSame(self::str($case, 'sealed_sha256'), hash('sha256', $sealed), $name);
                $this->assertSame($data, Sealer::openAs($layout, $key, $row, $version, $sealed), $name);

                continue;
            }
            $data = self::bin($case, 'data');
            $this->assertSame(self::str($case, 'k_p'), bin2hex(Sealer::purposeKey($layout, $key)), $name);
            $header = Sealer::MAGIC.Sealer::VERSION.pack('n', $layout->id).$nonce;
            $this->assertSame(self::str($case, 'aad'), bin2hex(Sealer::aad($header, $layout, $row, $version)), $name);
            $this->assertSame(self::str($case, 'sealed'), bin2hex(Sealer::sealAs($layout, $key, $row, $version, $data, $nonce)), $name);
            $this->assertSame($data, Sealer::openAs($layout, $key, $row, $version, self::bin($case, 'sealed')), $name);
        }
    }

    public function test_every_negative_dxs1_vector_is_refused(): void
    {
        $vectors = self::vectors();
        $checked = 0;
        foreach (self::list($vectors['negative'] ?? null) as $case) {
            if (self::str($case, 'format') !== 'dxs1') {
                continue;
            }
            $layout = self::layout($vectors, self::int($case, 'purpose'), self::str($case, 'table'), self::str($case, 'column'));
            try {
                Sealer::openAs($layout, self::bin($case, 'key'), self::str($case, 'row'), self::int($case, 'version'), self::bin($case, 'sealed'));
                $this->fail('opened: '.self::str($case, 'case'));
            } catch (SealFailure $failure) {
                $this->assertNotSame('refused', $failure->reason, self::str($case, 'case'));
            }
            $checked++;
        }
        $this->assertGreaterThan(5, $checked);
    }

    public function test_the_web_purposes_match_the_registry(): void
    {
        $registry = [];
        foreach (self::list(self::map(self::vectors()['constants'] ?? null)['purposes'] ?? null) as $purpose) {
            $registry[self::int($purpose, 'id')] = $purpose;
        }
        foreach (Purpose::cases() as $purpose) {
            $row = $registry[$purpose->value] ?? null;
            $this->assertIsArray($row, $purpose->name);
            $this->assertSame(self::str($row, 'label'), $purpose->label(), $purpose->name);
            $this->assertSame(self::str($row, 'pad') === 'padme', $purpose->padded(), $purpose->name);
            $this->assertSame(($row['text'] ?? null) === true, $purpose->isText(), $purpose->name);
            $this->assertSame(($row['epoch_key'] ?? null) === null, $purpose->epochKey() === null, $purpose->name);
            if ($purpose === Purpose::Session) {
                $this->assertGreaterThanOrEqual(self::int($row, 'max_len'), $purpose->maxBytes());
            } else {
                $this->assertSame(self::int($row, 'max_len'), $purpose->maxBytes(), $purpose->name);
            }
        }
        $this->assertSame(['valkey', 'doxland:web:session'], [Purpose::Session->table(), Purpose::Session->column()]);
        $this->assertSame(['valkey', 'doxland:web:cache'], [Purpose::Cache->table(), Purpose::Cache->column()]);
    }

    public function test_login_and_ip_tags_match_the_vectors(): void
    {
        $tags = self::map(self::vectors()['tags'] ?? null);
        $keys = self::map($tags['keys'] ?? null);
        $login = (string) hex2bin(self::str($keys, 'web.login'));
        $days = [20760 => (string) hex2bin(self::str($keys, 'ip_day_20760')), 20761 => (string) hex2bin(self::str($keys, 'ip_day_20761'))];
        $service = new Tags(new KeyCache(self::keyd($login, $days)));

        foreach (self::list($tags['login_verifier'] ?? null) as $case) {
            $this->assertSame(self::str($case, 'verifier'), bin2hex($service->verifier(self::str($case, 'user_uuid'), self::bin($case, 'auth_key'))));
        }
        foreach (self::list($tags['login_username'] ?? null) as $case) {
            $this->assertSame(self::str($case, 'tag'), bin2hex($service->username(self::str($case, 'typed'))));
        }
        foreach (self::list($tags['ip'] ?? null) as $case) {
            $this->assertSame(self::str($case, 'day_20760'), bin2hex($service->ip(self::str($case, 'ip'), 20760)), self::str($case, 'ip'));
            $this->assertSame(self::str($case, 'day_20761'), bin2hex($service->ip(self::str($case, 'ip'), 20761)), self::str($case, 'ip'));
        }
    }

    /** @param array<int, string> $days */
    private static function keyd(string $login, array $days): Keyd
    {
        return new class($login, $days) implements Keyd
        {
            /** @param array<int, string> $days */
            public function __construct(private readonly string $login, private readonly array $days) {}

            public function hello(): Hello
            {
                throw new LogicException('not used');
            }

            public function newDataKey(int $domain, string $ref): DataKey
            {
                throw new LogicException('not used');
            }

            public function unwrap(array $keys): array
            {
                throw new LogicException('not used');
            }

            public function rewrap(array $keys): array
            {
                throw new LogicException('not used');
            }

            public function purposeKey(KeyPurpose $purpose, int $version): ?PurposeKey
            {
                return match (true) {
                    $purpose === KeyPurpose::WebLogin => new PurposeKey($purpose, $version, $this->login, PHP_INT_MAX),
                    $purpose === KeyPurpose::Ip && isset($this->days[$version]) => new PurposeKey($purpose, $version, $this->days[$version], PHP_INT_MAX),
                    default => null,
                };
            }

            public function reportUsage(int $generation, int $domain, int $rows): void {}
        };
    }

    /** @param array<array-key, mixed> $vectors */
    private static function layout(array $vectors, int $id, string $table, string $column): Layout
    {
        foreach (self::list(self::map($vectors['constants'] ?? null)['purposes'] ?? null) as $purpose) {
            if (self::int($purpose, 'id') === $id) {
                return new Layout($id, self::str($purpose, 'label'), $table, $column, self::str($purpose, 'pad') === 'padme', ($purpose['text'] ?? null) === true, self::int($purpose, 'max_len'));
            }
        }
        throw new LogicException('unknown purpose '.$id);
    }

    /** @return array<array-key, mixed> */
    private static function vectors(): array
    {
        $raw = file_get_contents(dirname(__DIR__, 4).'/docs/vectors/storage-v1.json');
        $data = json_decode(is_string($raw) ? $raw : '', true, 64, JSON_THROW_ON_ERROR);

        return is_array($data) ? $data : [];
    }

    /** @return array<array-key, mixed> */
    private static function map(mixed $value): array
    {
        return is_array($value) ? $value : [];
    }

    /** @return list<array<array-key, mixed>> */
    private static function list(mixed $value): array
    {
        $out = [];
        foreach (is_array($value) ? $value : [] as $item) {
            if (is_array($item)) {
                $out[] = $item;
            }
        }

        return $out;
    }

    /** @param array<array-key, mixed> $case */
    private static function str(array $case, string $key): string
    {
        $value = $case[$key] ?? null;

        return is_string($value) ? $value : throw new LogicException('missing '.$key);
    }

    /** @param array<array-key, mixed> $case */
    private static function int(array $case, string $key): int
    {
        $value = $case[$key] ?? null;

        return is_int($value) ? $value : throw new LogicException('missing '.$key);
    }

    /** @param array<array-key, mixed> $case */
    private static function bin(array $case, string $key): string
    {
        $value = hex2bin(self::str($case, $key));

        return is_string($value) ? $value : throw new LogicException('not hex: '.$key);
    }
}
