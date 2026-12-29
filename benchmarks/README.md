# 速度回帰検査

CIでは5台のLinux runnerを使い、それぞれで基準コミットと変更後のreleaseビルドを交互に7組測ります。
PRでは対象ブランチの先端、pushではpush前のコミット、週次実行では直前のコミットを基準にします。
両方に同じ測定コードと辞書を使い、RustとC++のツールチェーンも揃えます。

C ABI経由で、かな入力、通常の変換、512候補ある読みをAI有効／無効で測ります。
打鍵、Space、確定の時間を分けて記録します。
辞書には合成した1万件の見出しを使い、ユーザー辞書や個人の設定は使いません。
SKK serverは有効にしたまま測り、ローカル辞書へのヒットで外部問い合わせが発生した場合も失敗させます。
実モデルの採点も、文脈の先読み後に4候補と8候補で比較します。

指標ごとに、p50は25%、p99は50%を超えて遅くなり、かつ差が1µsを超える結果が7組中5組以上あれば、そのrunnerでは速度回帰とみなします。
同じ指標が5台中3台以上で速度回帰となった場合にCIを失敗させます。
実装が同じビルド同士でも、1回の実行の7組すべてで片方だけが約1.3倍遅くなった例があります。原因は未特定のため、別のrunnerでも再現するかで判定します。
ビルドや測定の異常は、1台でも起きればCIを失敗させます。
測定値と比較結果はActionsのサマリーと、runnerごとの`performance-comparison-1`から`performance-comparison-5`の成果物に残します。
速度回帰で失敗した実行を測り直すときは、`performance-result`だけでなく`performance`のジョブも再実行します。
`performance-result`だけの再実行では、保存済みの同じ結果を集計し直すだけです。
共有runnerの揺れを抑えるための判定なので、小幅な劣化の検出や実機での体感評価を置き換えるものではありません。
C ABIの外にあるフロントエンドの処理やプロセス間通信は、この相対比較の対象外です。

ローカルでは基準となるチェックアウトを用意し、次の順に実行します。
同じRust toolchainを両ビルドに使ってください。モデルとllama.cppの取得にはネットワークが必要です。

```sh
bash scripts/build-performance.sh /path/to/reference-checkout
python3 scripts/check-performance.py \
  --baseline-input build/performance/baseline/input \
  --candidate-input build/performance/candidate/input \
  --baseline-worker /path/to/reference-checkout/build/zenz/tgskk-zenz-worker \
  --candidate-worker build/zenz/tgskk-zenz-worker \
  --model build/models/zenz-v3.2-small-Q5_K_M.gguf \
  --baseline-revision BASE_SHA --candidate-revision HEAD_SHA \
  --output build/performance/comparison.json
```

ローカルの実行は1台分の判定で、速度回帰があれば終了コード1を返します。
CIでは`--report-only`を付けて各runnerの結果だけを保存し、`scripts/summarize-performance.py`で集計します。
