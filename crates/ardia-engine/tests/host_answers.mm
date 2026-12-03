#import "answers.h"

#include <cstdio>
#include <cstring>

int main(int argc, char **argv) {
  @autoreleasepool {
    if (argc != 2) return 64;
    NSData *input = [NSFileHandle.fileHandleWithStandardInput readDataToEndOfFile];
    NSString *reply = [[NSString alloc] initWithData:input encoding:NSUTF8StringEncoding];
    id answer = ardia_answers::ParseAnswer(reply.UTF8String);
    id seen = nil;
    if (strcmp(argv[1], "menuItems") == 0) seen = ardia_answers::MenuItems(answer);
    else if (strcmp(argv[1], "contextMenuRun") == 0) seen = ardia_answers::ContextMenuRun(answer);
    else if (strcmp(argv[1], "chosenPaths") == 0) seen = ardia_answers::ChosenPaths(answer);
    else return 64;
    NSData *output = seen ? [NSJSONSerialization dataWithJSONObject:seen options:NSJSONWritingSortedKeys error:nil] : nil;
    fwrite(output ? output.bytes : "null", 1, output ? output.length : 4, stdout);
    return 0;
  }
}
