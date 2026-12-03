<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use App\Models\User;

final class PasskeyOptions
{
    public const TIMEOUT_MS = 120_000;

    /**
     * @param  list<Passkey>  $existing
     * @return array<string, mixed>
     */
    public static function creation(User $user, string $handle, string $challenge, array $existing): array
    {
        return [
            'rp' => ['id' => RelyingParty::id(), 'name' => RelyingParty::NAME],
            'user' => ['id' => Base64Url::encode($handle), 'name' => $user->username, 'displayName' => $user->username],
            'challenge' => $challenge,
            'pubKeyCredParams' => array_map(static fn (int $alg): array => ['type' => 'public-key', 'alg' => $alg], CoseKey::ALGORITHMS),
            'timeout' => self::TIMEOUT_MS,
            'attestation' => 'none',
            'authenticatorSelection' => ['residentKey' => 'discouraged', 'userVerification' => 'required'],
            'excludeCredentials' => array_map(static fn (Passkey $passkey): array => $passkey->descriptor(), $existing),
            'extensions' => ['credProps' => true],
        ];
    }

    /**
     * @param  list<Passkey>  $allowed
     * @return array<string, mixed>
     */
    public static function request(string $challenge, array $allowed): array
    {
        return [
            'challenge' => $challenge,
            'rpId' => RelyingParty::id(),
            'timeout' => self::TIMEOUT_MS,
            'userVerification' => 'required',
            'allowCredentials' => array_map(static fn (Passkey $passkey): array => $passkey->descriptor(), $allowed),
        ];
    }
}
