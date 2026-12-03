<?php

declare(strict_types=1);

namespace App\Support;

use Closure;
use JsonException;
use RuntimeException;

final readonly class StateFile
{
    public const MAX_BYTES = 16384;

    public const LOCK_ATTEMPTS = 200;

    public const LOCK_PAUSE_US = 500;

    private const NAME = '/\A[a-z][a-z0-9_-]{0,31}\.json\z/';

    public function __construct(private string $path)
    {
        if (preg_match(self::NAME, basename($path)) !== 1 || ! str_starts_with($path, '/')) {
            throw new RuntimeException('Invalid state file path.');
        }
    }

    public function path(): string
    {
        return $this->path;
    }

    /**
     * @template T
     *
     * @param  Closure(array<string, mixed>): array{0: array<string, mixed>|null, 1: T}  $change
     * @return T
     */
    public function update(Closure $change): mixed
    {
        $directory = dirname($this->path);
        if (! is_dir($directory) && ! @mkdir($directory, 0700, true) && ! is_dir($directory)) {
            throw new StateFileUnavailable('directory');
        }
        $lock = @fopen($this->path.'.lock', 'c');
        if ($lock === false) {
            throw new StateFileUnavailable('lock_open');
        }
        try {
            if (! self::lock($lock)) {
                throw new StateFileUnavailable('lock');
            }
            $state = $this->read();
            [$next, $result] = $change($state);
            if ($next !== null && $next !== $state) {
                $this->write($next);
            }

            return $result;
        } finally {
            flock($lock, LOCK_UN);
            fclose($lock);
        }
    }

    /** @param resource $handle */
    private static function lock($handle): bool
    {
        for ($attempt = 1; $attempt <= self::LOCK_ATTEMPTS; $attempt++) {
            $wouldBlock = 0;
            if (flock($handle, LOCK_EX | LOCK_NB, $wouldBlock)) {
                return true;
            }
            if ($wouldBlock !== 1 || $attempt === self::LOCK_ATTEMPTS) {
                return false;
            }
            usleep(self::LOCK_PAUSE_US);
        }

        return false;
    }

    /** @return array<string, mixed> */
    public function read(): array
    {
        if (! is_file($this->path) || is_link($this->path)) {
            return [];
        }
        $raw = @file_get_contents($this->path, false, null, 0, self::MAX_BYTES + 1);
        if (! is_string($raw) || $raw === '' || mb_strlen($raw, '8bit') > self::MAX_BYTES) {
            return [];
        }
        try {
            $decoded = json_decode($raw, true, 8, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return [];
        }
        if (! is_array($decoded) || array_is_list($decoded)) {
            return [];
        }
        $state = [];
        foreach ($decoded as $key => $value) {
            if (is_string($key)) {
                $state[$key] = $value;
            }
        }

        return $state;
    }

    /** @param array<string, mixed> $state */
    private function write(array $state): void
    {
        try {
            $encoded = json_encode($state, JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            throw new StateFileUnavailable('encode');
        }
        if (mb_strlen($encoded, '8bit') > self::MAX_BYTES) {
            throw new StateFileUnavailable('too_large');
        }
        $temporary = $this->path.'.'.bin2hex(random_bytes(8)).'.tmp';
        $handle = @fopen($temporary, 'x');
        if ($handle === false) {
            throw new StateFileUnavailable('temp_open');
        }
        $written = @fwrite($handle, $encoded);
        fclose($handle);
        if ($written !== mb_strlen($encoded, '8bit') || ! @chmod($temporary, 0600) || ! @rename($temporary, $this->path)) {
            @unlink($temporary);

            throw new StateFileUnavailable('write');
        }
    }
}
