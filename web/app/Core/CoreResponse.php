<?php

declare(strict_types=1);

namespace App\Core;

final readonly class CoreResponse
{
    /**
     * @param  array<string, mixed>  $json
     */
    public function __construct(
        public int $status,
        public array $json,
        public ?int $retryAfterHeader = null,
        public bool $oversized = false,
    ) {}

    public function ok(): bool
    {
        return $this->status >= 200 && $this->status < 300;
    }

    public function errorCode(): ?string
    {
        $code = $this->error()['code'] ?? null;

        return is_string($code) && preg_match('/\A[a-z_]{1,64}\z/', $code) === 1 ? $code : null;
    }

    public function errorReason(): ?string
    {
        $reason = $this->error()['reason'] ?? null;

        return is_string($reason) && preg_match('/\A[a-z_]{1,32}\z/', $reason) === 1 ? $reason : null;
    }

    /** @return array<string, mixed>|null */
    public function errorPaste(): ?array
    {
        $paste = $this->error()['paste'] ?? null;
        if (! is_array($paste)) {
            return null;
        }
        $out = [];
        foreach ($paste as $key => $value) {
            if (is_string($key)) {
                $out[$key] = $value;
            }
        }

        return $out;
    }

    /** @return array<string, list<string>> */
    public function fieldErrors(): array
    {
        $fields = $this->error()['fields'] ?? null;
        if (! is_array($fields)) {
            return [];
        }
        $out = [];
        foreach ($fields as $field => $codes) {
            if (! is_string($field) || preg_match('/\A[a-z_]{1,64}\z/', $field) !== 1 || ! is_array($codes)) {
                continue;
            }
            $valid = [];
            foreach ($codes as $code) {
                if (is_string($code) && preg_match('/\A[a-z_]{1,64}\z/', $code) === 1) {
                    $valid[] = $code;
                }
            }
            if ($valid !== []) {
                $out[$field] = $valid;
            }
        }

        return $out;
    }

    /** @return array{content?: array{limit: int}, expiry?: array{allowed: list<string>}} */
    public function fieldsMeta(): array
    {
        $meta = $this->error()['fields_meta'] ?? null;
        if (! is_array($meta)) {
            return [];
        }
        $out = [];
        $limit = is_array($meta['content'] ?? null) ? ($meta['content']['limit'] ?? null) : null;
        if (is_int($limit) && $limit >= 1 && $limit <= 2_097_152) {
            $out['content'] = ['limit' => $limit];
        }
        $allowed = is_array($meta['expiry'] ?? null) ? ($meta['expiry']['allowed'] ?? null) : null;
        if (is_array($allowed) && array_is_list($allowed) && count($allowed) <= 7) {
            $known = array_values(array_filter($allowed, static fn (mixed $value): bool => in_array($value, ['never', '10m', '1h', '1d', '1w', '1M', '1y'], true)));
            if ($known !== [] && count($known) === count($allowed)) {
                $out['expiry'] = ['allowed' => array_map(strval(...), $known)];
            }
        }

        return $out;
    }

    public function retryAfter(): ?int
    {
        $value = $this->error()['retry_after'] ?? null;
        if (is_int($value) && $value >= 0) {
            return min($value, 86400);
        }

        return $this->retryAfterHeader;
    }

    /** @return array<array-key, mixed> */
    private function error(): array
    {
        $error = $this->json['error'] ?? null;

        return is_array($error) ? $error : [];
    }
}
