from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
ARDIA = REPO / 'engine/chromium/src/chrome/browser/ardia'

FIXTURE = r"""
#include <algorithm>
#include <cassert>
#include <iterator>
#include <vector>

#include "base/values.h"

namespace base {
struct Uuid {
  static Uuid ParseLowercase(const std::string&) { return {}; }
  bool is_valid() const { return true; }
};
struct Time {
  static Time FromMillisecondsSinceUnixEpoch(double) { return {}; }
};
std::u16string UTF8ToUTF16(const std::string& text) {
  return {text.begin(), text.end()};
}
}
#define FROM_HERE 0

struct GURL {
  explicit GURL(const std::string& text) : text(text) {}
  bool is_valid() const { return !text.empty(); }
  std::string text;
};

namespace bookmarks::metrics {
enum class BookmarkEditSource { kOther };
}

struct BookmarkNode {
  using MetaInfoMap = std::map<std::string, std::string>;
  std::string id;
  bool folder;
  std::vector<const BookmarkNode*> children_;
  mutable MetaInfoMap meta;
  const auto& children() const { return children_; }
  bool is_url() const { return !folder; }
  bool is_folder() const { return folder; }
};

struct BookmarkModel {
  BookmarkNode bar{"bar", true};
  BookmarkNode folder{"folder", true};
  BookmarkNode url{"url", false};

  BookmarkModel() {
    bar.children_.push_back(&folder);
    folder.children_.push_back(&url);
  }

  bool is_permanent_node(const BookmarkNode* node) const { return node == &bar; }
  void SetNodeMetaInfo(const BookmarkNode* node, const std::string& key,
                       const std::string& value) {
    node->meta[key] = value;
  }
  void DeleteNodeMetaInfo(const BookmarkNode* node, const std::string& key) {
    node->meta.erase(key);
  }
  void SetTitle(const BookmarkNode*, const std::u16string&,
                bookmarks::metrics::BookmarkEditSource) {}
  void SetURL(const BookmarkNode*, const GURL&,
              bookmarks::metrics::BookmarkEditSource) {}

  template <typename... Args> void Remove(Args&&...) { assert(false); }
  template <typename... Args> void AddFolder(Args&&...) { assert(false); }
  template <typename... Args> void AddURL(Args&&...) { assert(false); }
};

const BookmarkNode* Find(BookmarkModel* model, const std::string& id) {
  for (const auto* node : {&model->bar, &model->folder, &model->url}) {
    if (node->id == id) {
      return node;
    }
  }
  return nullptr;
}

bool IsAncestor(const BookmarkNode*, const BookmarkNode*) { return false; }
void MoveTo(BookmarkModel*, const BookmarkNode*, const BookmarkNode*, double) {
  assert(false);
}
size_t Clamp(double, const BookmarkNode*) { return 0; }
"""

SCENARIOS = r"""
int main() {
  BookmarkModel model;
  const auto* folder = Find(&model, "folder");
  const auto* url = Find(&model, "url");
  auto apply = [&](const BookmarkNode* node, base::DictValue fields) {
    fields.Set("op", "update").Set("id", node->id);
    const auto op = ParseOp(base::Value(std::move(fields)));
    assert(op);
    const auto result = Apply(&model, *op);
    assert(Find(&model, "folder") == folder);
    assert(Find(&model, "url") == url);
    assert(folder->children() == std::vector<const BookmarkNode*>{url});
    return result;
  };

  for (const auto* node : {folder, url}) {
    assert(apply(node, base::DictValue().Set("key", "first")) == Result::kApplied);
    assert(node->meta.at(kSyncKey) == "first");
    assert(apply(node, base::DictValue().Set("key", "second")) == Result::kApplied);
    assert(node->meta.at(kSyncKey) == "second");
    assert(apply(node, base::DictValue().Set("t", "renamed")) == Result::kApplied);
    assert(node->meta.at(kSyncKey) == "second");
    assert(apply(node, base::DictValue().Set("key", base::Value())) == Result::kApplied);
    assert(!node->meta.contains(kSyncKey));
    assert(apply(node, base::DictValue().Set("key", "third")) == Result::kApplied);
    assert(apply(node, base::DictValue().Set("key", "")) == Result::kApplied);
    assert(!node->meta.contains(kSyncKey));
  }

  assert(apply(&model.bar, base::DictValue().Set("key", "forbidden")) == Result::kFailed);
  assert(model.bar.meta.empty());
}
"""


class BookmarkSyncKey(unittest.TestCase):
    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_key_updates_preserve_the_node_and_its_children(self):
        source = (ARDIA / 'ac_bookmarks.cc').read_text()
        key = next(line for line in source.splitlines() if line.startswith('constexpr char kSyncKey[]'))
        start = source.index('enum class Result')
        end = source.index('\n}\n\n}\n\n}\n\nusing ardia::Call;', start) + 2
        with tempfile.TemporaryDirectory(prefix='ardia-bookmark-sync-key-') as directory:
            cpp = Path(directory) / 'fixture.cc'
            binary = Path(directory) / 'fixture'
            cpp.write_text(FIXTURE + key + '\n' + source[start:end] + '\n' + SCENARIOS)
            subprocess.run(['clang++', '-std=c++20', '-I', str(ARDIA / 'tests/extension_replica'),
                            str(cpp), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True)
