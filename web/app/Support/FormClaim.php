<?php

declare(strict_types=1);

namespace App\Support;

final readonly class FormClaim
{
    public const INVALID = 'invalid';

    public const ACQUIRED = 'acquired';

    public const DONE = 'done';

    public const PENDING = 'pending';

    /**
     * @param  self::INVALID|self::ACQUIRED|self::DONE|self::PENDING  $status
     * @param  'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner'  $form
     */
    private function __construct(
        public string $status,
        public string $form,
        public ?string $hash,
        public ?string $token,
        public ?string $result,
        public int $ttl,
    ) {}

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    public static function invalid(string $form): self
    {
        return new self(self::INVALID, $form, null, null, null, 0);
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    public static function acquired(string $form, string $hash, string $token, int $ttl): self
    {
        return new self(self::ACQUIRED, $form, $hash, $token, null, $ttl);
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    public static function done(string $form, string $hash, string $token, string $result, int $ttl): self
    {
        return new self(self::DONE, $form, $hash, $token, $result, $ttl);
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    public static function pending(string $form, string $hash, string $token, int $ttl): self
    {
        return new self(self::PENDING, $form, $hash, $token, null, $ttl);
    }

    public function isAcquired(): bool
    {
        return $this->status === self::ACQUIRED;
    }
}
