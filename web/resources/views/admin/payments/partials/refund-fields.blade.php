@use('App\Pay\Data\Chains')
@php
    $fieldName = static fn (string $field): string => ($fieldPrefix ?? '').$field;
    $needed = ($required ?? true) === true;
@endphp
<label for="{{ $prefix }}-network">{{ __('admin.payments.columns.network') }}</label>
<div class="ctl">
<span class="select"><select id="{{ $prefix }}-network" name="{{ $fieldName('network') }}" @if ($needed) required @endif>
@unless ($needed)
<option value="">-</option>
@endunless
@foreach (Chains::NAMES as $code => $name)
<option value="{{ $code }}" @selected(old($fieldName('network'), $network ?? null) === $code)>{{ $name }}</option>
@endforeach
</select></span>
<x-field-error :messages="$errors->get($fieldName('network'))" />
</div>
<label for="{{ $prefix }}-asset">{{ __('admin.payments.columns.asset') }}</label>
<div class="ctl">
<span class="select"><select id="{{ $prefix }}-asset" name="{{ $fieldName('asset') }}" @if ($needed) required @endif>
@unless ($needed)
<option value="">-</option>
@endunless
@foreach (Chains::ASSETS as $code)
<option value="{{ $code }}" @selected(old($fieldName('asset'), $asset ?? null) === $code)>{{ $code }}</option>
@endforeach
</select></span>
<x-field-error :messages="$errors->get($fieldName('asset'))" />
</div>
<label for="{{ $prefix }}-amount">{{ __('admin.payments.refund.amount') }}</label>
<div class="ctl">
<input type="text" id="{{ $prefix }}-amount" name="{{ $fieldName('amount') }}" @if ($needed) required @endif maxlength="80" pattern="(0|[1-9][0-9]*)(\.[0-9]*[1-9])?" inputmode="decimal" autocomplete="off" dir="ltr" class="code-input" value="{{ old($fieldName('amount')) }}" aria-describedby="{{ $prefix }}-amount-hint">
<x-field-error :messages="$errors->get($fieldName('amount'))" />
<span class="hint" id="{{ $prefix }}-amount-hint">{{ __('admin.payments.refund.amount_hint') }}</span>
</div>
<label for="{{ $prefix }}-txid">{{ __('admin.payments.refund.txid') }}</label>
<div class="ctl">
<input type="text" id="{{ $prefix }}-txid" name="{{ $fieldName('txid') }}" @if ($needed) required minlength="32" @endif maxlength="128" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" value="{{ old($fieldName('txid')) }}" aria-describedby="{{ $prefix }}-txid-hint">
<x-field-error :messages="$errors->get($fieldName('txid'))" />
<span class="hint" id="{{ $prefix }}-txid-hint">{{ __('admin.payments.refund.txid_hint') }}</span>
</div>
