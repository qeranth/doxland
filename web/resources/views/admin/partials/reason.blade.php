@php
    $field = is_string($prefix ?? null) && preg_match('/\A[a-z][a-z0-9-]{0,31}\z/', $prefix) === 1 ? $prefix.'-reason' : 'reason';
@endphp
<label for="{{ $field }}">{{ __('admin.common.reason') }}</label>
<div class="ctl">
<input type="text" id="{{ $field }}" name="reason" required maxlength="500" autocomplete="off" aria-describedby="{{ $field }}-hint">
<span class="hint" id="{{ $field }}-hint">{{ __('admin.common.reason_hint') }}</span>
</div>
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm') }}</label></div>
