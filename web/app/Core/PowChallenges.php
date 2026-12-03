<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\PowChallenge;
use InvalidArgumentException;

final class PowChallenges
{
    public const SCOPES = ['paste', 'report', 'register'];

    public function __construct(private readonly CoreClient $core) {}

    public function issue(string $scope, Actor $actor): ?PowChallenge
    {
        if (! in_array($scope, self::SCOPES, true)) {
            throw new InvalidArgumentException('Unknown proof-of-work scope.');
        }
        $response = $this->core->post('/pow/challenge', ['scope' => $scope], $actor);
        if ($response->status === 429) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return PowChallenge::fromArray($response->json);
    }

    /**
     * @return array{challenge: string, nonce: string}|null|false
     */
    public static function solution(mixed $challenge, mixed $nonce, string $scope): array|null|false
    {
        $challenge = is_string($challenge) ? $challenge : '';
        $nonce = is_string($nonce) ? $nonce : '';
        if ($challenge === '' && $nonce === '') {
            return null;
        }
        if (preg_match(PowChallenge::PATTERN, $challenge) !== 1
            || ! str_starts_with($challenge, 'v1.'.$scope.'.')
            || preg_match('/\A(0|[1-9][0-9]{0,19})\z/', $nonce) !== 1) {
            return false;
        }

        return ['challenge' => $challenge, 'nonce' => $nonce];
    }
}
