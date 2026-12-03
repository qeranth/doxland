@php
    $bulkField = $kind === 'paste' ? 'reason' : 'note';
@endphp
<details class="more adm-bulk" @if ($errors->hasAny(['action', 'targets', 'reason', 'note'])) open @endif>
<summary>[&nbsp;{{ __('admin.bulk.act') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<form method="post" action="{{ route('admin.bulk') }}" id="bulk" class="bulk">
@csrf
<label for="bulk-action">{{ __('admin.bulk.action') }}</label>
<span class="select"><select id="bulk-action" name="action" required>
<option value="">{{ __('admin.bulk.choose') }}</option>
@foreach ($actions as $action)
<option value="{{ $action }}">{{ __('admin.bulk.actions.'.$action) }}</option>
@endforeach
</select></span>
<label for="bulk-text">{{ $bulkField === 'reason' ? __('admin.common.reason') : __('admin.common.note') }}</label>
<input type="text" id="bulk-text" name="{{ $bulkField }}" maxlength="500" autocomplete="off" @if ($bulkField === 'reason') required @endif aria-describedby="bulk-hint">
<x-button>{{ __('admin.bulk.preview') }}</x-button>
<span class="hint" id="bulk-hint">{{ __('admin.bulk.hint') }}</span>
</form>
</div>
</details>
