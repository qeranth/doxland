<?php

declare(strict_types=1);

namespace Tests\Support;

use App\Auth\WebAuthn\Base64Url;
use App\Auth\WebAuthn\CoseKey;
use InvalidArgumentException;
use OpenSSLAsymmetricKey;
use RuntimeException;

final class SyntheticAuthenticator
{
    public string $credentialId;

    public int $signCount = 0;

    public int $flags = 0x01 | 0x04;

    private string $ed25519Secret = '';

    private string $ed25519Public = '';

    private ?OpenSSLAsymmetricKey $key = null;

    public function __construct(
        public readonly int $algorithm = CoseKey::ES256,
        public readonly string $origin = 'http://localhost:21080',
        public readonly string $rpId = 'localhost',
    ) {
        $this->credentialId = random_bytes(32);
        if ($algorithm === CoseKey::EDDSA) {
            $pair = sodium_crypto_sign_keypair();
            $this->ed25519Secret = sodium_crypto_sign_secretkey($pair);
            $this->ed25519Public = sodium_crypto_sign_publickey($pair);

            return;
        }
        $options = $algorithm === CoseKey::ES256
            ? ['private_key_type' => OPENSSL_KEYTYPE_EC, 'curve_name' => 'prime256v1']
            : ['private_key_type' => OPENSSL_KEYTYPE_RSA, 'private_key_bits' => 2048];
        $key = openssl_pkey_new($options);
        if (! $key instanceof OpenSSLAsymmetricKey) {
            throw new RuntimeException('key generation failed');
        }
        $this->key = $key;
    }

    /** @return list<array{0: int|string, 1: mixed}> */
    public function coseEntries(): array
    {
        if ($this->algorithm === CoseKey::EDDSA) {
            return [[1, 1], [3, -8], [-1, 6], [-2, new Bytes($this->ed25519Public)]];
        }
        $details = $this->key === null ? false : openssl_pkey_get_details($this->key);
        if (! is_array($details)) {
            throw new RuntimeException('no key details');
        }
        if ($this->algorithm === CoseKey::ES256) {
            $ec = $details['ec'] ?? null;
            $x = is_array($ec) ? ($ec['x'] ?? null) : null;
            $y = is_array($ec) ? ($ec['y'] ?? null) : null;
            if (! is_string($x) || ! is_string($y)) {
                throw new RuntimeException('no ec point');
            }

            return [[1, 2], [3, -7], [-1, 1], [-2, new Bytes(mb_str_pad($x, 32, "\0", STR_PAD_LEFT, '8bit'))], [-3, new Bytes(mb_str_pad($y, 32, "\0", STR_PAD_LEFT, '8bit'))]];
        }
        $rsa = $details['rsa'] ?? null;
        $n = is_array($rsa) ? ($rsa['n'] ?? null) : null;
        $e = is_array($rsa) ? ($rsa['e'] ?? null) : null;
        if (! is_string($n) || ! is_string($e)) {
            throw new RuntimeException('no rsa key');
        }

        return [[1, 3], [3, -257], [-1, new Bytes($n)], [-2, new Bytes($e)]];
    }

    /** @param list<array{0: int|string, 1: mixed}>|null $cose */
    public function attestedData(?array $cose = null, ?string $credentialId = null): string
    {
        $id = $credentialId ?? $this->credentialId;

        return str_repeat("\0", 16).pack('n', mb_strlen($id, '8bit')).$id.Cbor::map($cose ?? $this->coseEntries());
    }

    public function authData(bool $attested, ?int $flags = null, string $tail = '', ?string $rpId = null, ?string $attestedData = null): string
    {
        $flags ??= $this->flags | ($attested ? 0x40 : 0);

        return hash('sha256', $rpId ?? $this->rpId, true).chr($flags).pack('N', $this->signCount)
            .($attested ? ($attestedData ?? $this->attestedData()) : '').$tail;
    }

    /** @param array<string, mixed> $overrides */
    public function clientData(string $type, string $challenge, array $overrides = []): string
    {
        $data = array_merge(['type' => $type, 'challenge' => $challenge, 'origin' => $this->origin, 'crossOrigin' => false], $overrides);

        return (string) json_encode(array_filter($data, static fn (mixed $value): bool => $value !== '__absent__'), JSON_UNESCAPED_SLASHES);
    }

    /**
     * @param  array<string, mixed>  $client
     * @param  array<string, mixed>  $extra
     */
    public function registration(string $challenge, array $client = [], ?string $authData = null, array $extra = [], ?bool $rk = null, ?string $attestation = null): string
    {
        $attestationObject = $attestation ?? Cbor::map([['fmt', 'none'], ['attStmt', Cbor::raw(Cbor::map([]))], ['authData', new Bytes($authData ?? $this->authData(true))]]);
        $response = [
            'id' => Base64Url::encode($this->credentialId),
            'rawId' => Base64Url::encode($this->credentialId),
            'type' => 'public-key',
            'response' => [
                'clientDataJSON' => Base64Url::encode($this->clientData('webauthn.create', $challenge, $client)),
                'attestationObject' => Base64Url::encode($attestationObject),
                'transports' => ['internal', 'hybrid', 'quantum'],
            ],
        ];
        if ($rk !== null) {
            $response['clientExtensionResults'] = ['credProps' => ['rk' => $rk]];
        }

        return (string) json_encode(array_replace_recursive($response, $extra), JSON_UNESCAPED_SLASHES);
    }

    /**
     * @param  array<string, mixed>  $client
     * @param  array<string, mixed>  $extra
     */
    public function assertion(string $challenge, ?string $userHandle, array $client = [], ?string $authData = null, array $extra = [], ?string $signature = null): string
    {
        $this->signCount++;
        $data = $authData ?? $this->authData(false);
        $clientData = $this->clientData('webauthn.get', $challenge, $client);
        $response = [
            'id' => Base64Url::encode($this->credentialId),
            'rawId' => Base64Url::encode($this->credentialId),
            'type' => 'public-key',
            'response' => [
                'clientDataJSON' => Base64Url::encode($clientData),
                'authenticatorData' => Base64Url::encode($data),
                'signature' => Base64Url::encode($signature ?? $this->sign($data.hash('sha256', $clientData, true))),
                'userHandle' => $userHandle === null ? null : Base64Url::encode($userHandle),
            ],
        ];

        return (string) json_encode(array_replace_recursive($response, $extra), JSON_UNESCAPED_SLASHES);
    }

    public function sign(string $message): string
    {
        if ($this->algorithm === CoseKey::EDDSA) {
            return sodium_crypto_sign_detached($message, $this->ed25519Secret === '' ? throw new InvalidArgumentException('no key') : $this->ed25519Secret);
        }
        if ($this->key === null || ! openssl_sign($message, $signature, $this->key, OPENSSL_ALGO_SHA256) || ! is_string($signature)) {
            throw new RuntimeException('signing failed');
        }

        return $signature;
    }
}
