<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use App\Models\User;
use Illuminate\Contracts\Session\Session;
use Illuminate\Support\Facades\Log;

final readonly class Verifier
{
    public const MAX_RESPONSE = 16_384;

    public const MAX_CLIENT_DATA = 4096;

    private const REGISTRATION_KEYS = ['id', 'rawId', 'type', 'response', 'clientExtensionResults'];

    private const ASSERTION_KEYS = ['id', 'rawId', 'type', 'response'];

    public function __construct(
        private PasskeyStore $store,
        private PasskeyChallenges $challenges,
    ) {}

    public function register(Session $session, User $user, string $json, bool $passwordless): Registration
    {
        $credential = StrictJson::object($json, self::MAX_RESPONSE, 6);
        self::only($credential, self::REGISTRATION_KEYS, ['id', 'rawId', 'type', 'response']);
        $rawId = self::credentialId($credential);
        $response = JsonObject::members($credential['response']);
        self::only($response, ['clientDataJSON', 'attestationObject', 'transports'], ['clientDataJSON', 'attestationObject']);
        $clientData = Base64Url::decode($response['clientDataJSON'], self::MAX_CLIENT_DATA);
        $this->clientData($session, 'register', $clientData, 'webauthn.create');
        $rk = self::residentKey($credential['clientExtensionResults'] ?? null);
        $transports = self::transports($response['transports'] ?? []);

        $attestation = Cbor::decode(Base64Url::decode($response['attestationObject'], Cbor::MAX_INPUT));
        if (! $attestation instanceof CborMap || ! $attestation->hasExactly(['fmt', 'attStmt', 'authData'])
            || preg_match('/\A[a-z0-9-]{1,32}\z/', $attestation->text('fmt')) !== 1
            || ! $attestation->get('attStmt') instanceof CborMap) {
            throw new PasskeyFailure('attestation');
        }
        $authData = AuthenticatorData::parse($attestation->bytes('authData'), true);
        if (! hash_equals(RelyingParty::idHash(), $authData->rpIdHash)) {
            throw new PasskeyFailure('rp_id_hash');
        }
        if ($authData->credentialId === null || $authData->key === null || ! hash_equals($authData->credentialId, $rawId)) {
            throw new PasskeyFailure('credential_id');
        }
        if (! in_array($authData->key->algorithm, CoseKey::ALGORITHMS, true)) {
            throw new PasskeyFailure('algorithm');
        }
        if ($this->store->find($rawId) !== null) {
            throw new PasskeyFailure('credential_taken');
        }
        if ($this->store->count($user) >= Passkey::MAX_PER_USER) {
            throw new PasskeyFailure('passkey_limit');
        }
        if ($passwordless && $rk !== true) {
            throw new PasskeyFailure('passkey_not_discoverable');
        }

        return new Registration(
            credentialId: $rawId,
            publicKey: $authData->key->spki,
            algorithm: $authData->key->algorithm,
            signCount: $authData->signCount,
            backupEligible: $authData->backupEligible(),
            backupState: $authData->backupState(),
            discoverable: $rk === true,
            transports: $transports,
        );
    }

    public function assert(Session $session, string $purpose, string $json, ?User $expected): Assertion
    {
        $credential = StrictJson::object($json, self::MAX_RESPONSE, 6);
        self::only($credential, self::ASSERTION_KEYS, self::ASSERTION_KEYS);
        $rawId = self::credentialId($credential);
        $response = JsonObject::members($credential['response']);
        self::only($response, ['clientDataJSON', 'authenticatorData', 'signature', 'userHandle'], ['clientDataJSON', 'authenticatorData', 'signature']);
        $clientData = Base64Url::decode($response['clientDataJSON'], self::MAX_CLIENT_DATA);
        $this->clientData($session, $purpose, $clientData, 'webauthn.get');
        $rawAuthData = Base64Url::decode($response['authenticatorData'], AuthenticatorData::MAX_LENGTH);
        $signature = Base64Url::decode($response['signature'], 1024);
        $handle = ($response['userHandle'] ?? null) === null ? null : Base64Url::decode($response['userHandle'], 64);

        $passkey = $this->store->find($rawId);
        if ($passkey === null) {
            throw new PasskeyFailure('unknown_credential');
        }
        $stored = $this->store->storedHandle($passkey->userId);
        if ($purpose === 'login') {
            if (! $passkey->passwordless || $handle === null || $stored === null || ! hash_equals($stored, $handle)) {
                throw new PasskeyFailure('user_handle');
            }
        } elseif ($expected === null || $passkey->userId !== $expected->id || ($handle !== null && ($stored === null || ! hash_equals($stored, $handle)))) {
            throw new PasskeyFailure('foreign_credential');
        }

        $authData = AuthenticatorData::parse($rawAuthData, false);
        if (! hash_equals(RelyingParty::idHash(), $authData->rpIdHash)) {
            throw new PasskeyFailure('rp_id_hash');
        }
        if ($authData->backupEligible() !== $passkey->backupEligible) {
            throw new PasskeyFailure('backup_eligibility');
        }
        if (! self::signatureValid($passkey, $rawAuthData.hash('sha256', $clientData, true), $signature)) {
            throw new PasskeyFailure('signature');
        }
        if ($passkey->suspended()) {
            throw new PasskeyFailure('suspended');
        }
        $received = $authData->signCount;
        if (! ($received === 0 && $passkey->signCount === 0) && $received <= $passkey->signCount) {
            $this->store->suspend($passkey->id);
            Log::warning('passkey counter regression', ['event' => 'passkey_counter_regression']);

            throw new PasskeyFailure('counter_regression');
        }
        $user = User::query()->find($passkey->userId);
        if (! $user instanceof User) {
            throw new PasskeyFailure('user_missing');
        }
        if ($user->isBanned()) {
            throw new PasskeyFailure('banned');
        }
        if (! $this->store->recordUse($passkey, $received, $authData->backupState())) {
            throw new PasskeyFailure('concurrent_use');
        }

        return new Assertion($user, $passkey);
    }

    public static function signatureValid(Passkey $passkey, string $message, string $signature): bool
    {
        if ($passkey->algorithm === CoseKey::EDDSA) {
            $raw = CoseKey::ed25519Raw($passkey->publicKey);
            if ($raw === null || $raw === '' || $signature === '' || mb_strlen($signature, '8bit') !== SODIUM_CRYPTO_SIGN_BYTES || CoseKey::smallOrder($raw)) {
                return false;
            }

            return sodium_crypto_sign_verify_detached($signature, $message, $raw);
        }
        if ($passkey->algorithm !== CoseKey::ES256 && $passkey->algorithm !== CoseKey::RS256) {
            return false;
        }
        if ($passkey->algorithm === CoseKey::ES256 && ! self::derSignature($signature)) {
            return false;
        }
        $key = openssl_pkey_get_public(CoseKey::pem($passkey->publicKey));
        if ($key === false) {
            return false;
        }
        $details = openssl_pkey_get_details($key);
        $type = is_array($details) ? ($details['type'] ?? null) : null;
        $expected = $passkey->algorithm === CoseKey::ES256 ? OPENSSL_KEYTYPE_EC : OPENSSL_KEYTYPE_RSA;
        if ($type !== $expected) {
            return false;
        }

        return openssl_verify($message, $signature, $key, OPENSSL_ALGO_SHA256) === 1;
    }

    private static function derSignature(string $signature): bool
    {
        $length = mb_strlen($signature, '8bit');
        if ($length < 8 || $length > 72 || ord($signature[0]) !== 0x30 || ord($signature[1]) !== $length - 2) {
            return false;
        }
        $offset = 2;
        for ($part = 0; $part < 2; $part++) {
            if ($offset + 2 > $length || ord($signature[$offset]) !== 0x02) {
                return false;
            }
            $size = ord($signature[$offset + 1]);
            $offset += 2;
            if ($size < 1 || $size > 33 || $offset + $size > $length) {
                return false;
            }
            $first = ord($signature[$offset]);
            if ($first >= 0x80 || ($first === 0 && ($size === 1 || ord($signature[$offset + 1]) < 0x80))) {
                return false;
            }
            $offset += $size;
        }

        return $offset === $length;
    }

    private function clientData(Session $session, string $purpose, string $raw, string $type): void
    {
        $data = StrictJson::object($raw, self::MAX_CLIENT_DATA, 4);
        $challenge = Base64Url::decode($data['challenge'] ?? null, 64);
        if (! $this->challenges->take($session, $purpose, $challenge)) {
            throw new PasskeyFailure('challenge');
        }
        if (($data['type'] ?? null) !== $type) {
            throw new PasskeyFailure('client_type');
        }
        $origin = $data['origin'] ?? null;
        if (! is_string($origin) || ! hash_equals(RelyingParty::origin(), $origin)) {
            throw new PasskeyFailure('origin');
        }
        if (array_key_exists('crossOrigin', $data) && $data['crossOrigin'] !== false) {
            throw new PasskeyFailure('cross_origin');
        }
        if (array_key_exists('topOrigin', $data)) {
            throw new PasskeyFailure('top_origin');
        }
    }

    /** @param array<array-key, mixed> $credential */
    private static function credentialId(array $credential): string
    {
        if (($credential['type'] ?? null) !== 'public-key' || ! is_string($credential['id'] ?? null) || $credential['id'] !== ($credential['rawId'] ?? null)) {
            throw new PasskeyFailure('credential_shape');
        }
        $rawId = Base64Url::decode($credential['rawId'], 1023);
        if (mb_strlen($rawId, '8bit') < 16) {
            throw new PasskeyFailure('credential_id');
        }

        return $rawId;
    }

    private static function residentKey(mixed $extensions): ?bool
    {
        if ($extensions === null) {
            return null;
        }
        $members = JsonObject::members($extensions);
        self::only($members, ['credProps'], []);
        if (! array_key_exists('credProps', $members)) {
            return null;
        }
        $props = JsonObject::members($members['credProps']);
        self::only($props, ['rk'], []);
        $rk = $props['rk'] ?? null;
        if ($rk !== null && ! is_bool($rk)) {
            throw new PasskeyFailure('cred_props');
        }

        return $rk;
    }

    /** @return list<string> */
    private static function transports(mixed $value): array
    {
        if (! is_array($value) || ! array_is_list($value) || count($value) > 8) {
            throw new PasskeyFailure('transports');
        }
        $out = [];
        foreach ($value as $transport) {
            if (! is_string($transport) || mb_strlen($transport, '8bit') > 32) {
                throw new PasskeyFailure('transports');
            }
            if (in_array($transport, Passkey::TRANSPORTS, true) && ! in_array($transport, $out, true)) {
                $out[] = $transport;
            }
        }

        return $out;
    }

    /**
     * @param  array<array-key, mixed>  $members
     * @param  list<string>  $allowed
     * @param  list<string>  $required
     */
    private static function only(array $members, array $allowed, array $required): void
    {
        foreach (array_keys($members) as $key) {
            if (! in_array((string) $key, $allowed, true)) {
                throw new PasskeyFailure('unknown_member');
            }
        }
        foreach ($required as $key) {
            if (! array_key_exists($key, $members)) {
                throw new PasskeyFailure('missing_member');
            }
        }
    }
}
