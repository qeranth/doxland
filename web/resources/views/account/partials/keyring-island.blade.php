@use('App\View\JsonScript')
@if (is_array($keyring ?? null))
<script type="application/json" id="doxland-keyring">{{ JsonScript::encode($keyring) }}</script>
@endif
