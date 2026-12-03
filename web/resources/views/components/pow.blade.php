@props(['challenge' => null])
<input type="hidden" name="pow_challenge" value="">
<input type="hidden" name="pow_nonce" value="">
<span class="status" data-pow-status data-form-status aria-live="polite">{{ $challenge !== null ? __('common.pow.nojs') : __('common.pow.unavailable') }}</span>
