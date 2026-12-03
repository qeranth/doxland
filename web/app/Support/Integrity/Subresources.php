<?php

declare(strict_types=1);

namespace App\Support\Integrity;

use Illuminate\Support\Facades\Log;

final class Subresources
{
    private ?IntegrityManifest $manifest = null;

    private bool $loaded = false;

    private bool $reported = false;

    public function __construct(
        private readonly string $path,
        private readonly bool $strict,
    ) {}

    public function manifest(): ?IntegrityManifest
    {
        if (! $this->loaded) {
            $this->loaded = true;
            $this->manifest = IntegrityManifest::load($this->path);
        }

        return $this->manifest;
    }

    /**
     * @param  array<array-key, mixed>|null  $chunk
     * @return array<string, string|false>
     */
    public function attributes(?string $url, ?array $chunk = null): array
    {
        $path = is_string($url) ? parse_url($url, PHP_URL_PATH) : null;
        $sri = is_string($path) ? $this->manifest()?->sri($path) : null;
        $built = $chunk['integrity'] ?? null;
        if ($sri === null && is_string($built) && preg_match(IntegrityManifest::SRI, $built) === 1) {
            $sri = $built;
        }
        if ($sri !== null) {
            return ['integrity' => $sri, 'crossorigin' => 'anonymous'];
        }
        if (! $this->strict) {
            return [];
        }
        if (! $this->reported) {
            $this->reported = true;
            Log::critical('asset without integrity', ['event' => 'integrity_missing', 'manifest' => $this->manifest() !== null]);
        }

        return ['integrity' => IntegrityManifest::NEVER_MATCHES, 'crossorigin' => 'anonymous'];
    }
}
